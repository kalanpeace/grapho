//! Linux MCP transport. Only the Python reader chooses a board, supplies its
//! current snapshot path and grants preview access. No client file arguments.
use pyo3::{prelude::*, types::PyBytes};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

const MAX_LINE: u64 = 1024 * 1024;

#[pyclass]
#[derive(Default)]
pub struct Head {
    bytes: Vec<u8>,
    parsed: Option<Py<PyAny>>,
}

#[pymethods]
impl Head {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    // Compare the complete immutable snapshot. Size and mtime alone cannot
    // identify replacement files. LiveReader discards this object at reset.
    fn load(
        &mut self,
        py: Python<'_>,
        path: PathBuf,
        uid: u32,
        decode: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let mut f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = f.metadata()?;
        if !meta.is_file() || meta.uid() != uid {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "Invalid board snapshot",
            ));
        }
        let mut bytes = Vec::with_capacity(meta.len().min(65536) as usize);
        f.read_to_end(&mut bytes)?;
        if let Some(data) = &self.parsed {
            if bytes == self.bytes {
                return Ok(data.clone_ref(py));
            }
        }
        let data = decode.call1((PyBytes::new(py, &bytes),))?.unbind();
        self.bytes = bytes;
        self.parsed = Some(data.clone_ref(py));
        Ok(data)
    }
}

// Cap untrusted request lines and discard the rest of an overlong line as
// one unit. Never interpret a suffix of an invalid message as another call.
fn receive<R: BufRead>(input: &mut R, buf: &mut Vec<u8>) -> io::Result<usize> {
    buf.clear();
    let n = input.take(MAX_LINE + 1).read_until(b'\n', buf)?;
    if n > MAX_LINE as usize {
        if !buf.ends_with(b"\n") {
            input.skip_until(b'\n')?;
        }
        buf.clear();
    }
    Ok(n)
}

fn error(id: &Value, code: i32, message: &str) -> String {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}

struct Server {
    list: Value,
    init: Value,
    // Shared callback returns serialized result for this one read-only tool.
    check: Py<PyAny>,
}

impl Server {
    fn respond(&self, py: Python<'_>, line: &[u8]) -> PyResult<Option<String>> {
        let Ok(r) = serde_json::from_slice::<Value>(line) else {
            return Ok(Some(error(&Value::Null, -32700, "Parse error")));
        };
        if r["jsonrpc"] != "2.0" || !r["method"].is_string() {
            return Ok(Some(error(&Value::Null, -32600, "Invalid request")));
        }
        let Some(id) = r.get("id") else {
            return Ok(None);
        };
        let params = r.get("params");
        if params.is_some_and(|p| !p.is_object()) {
            return Ok(Some(error(id, -32602, "Invalid params")));
        }
        let p = &r["params"];
        let out = match r["method"].as_str().unwrap_or("") {
            "initialize" => {
                let mut init = self.init.clone();
                if matches!(
                    p["protocolVersion"].as_str(),
                    Some("2024-11-05" | "2025-03-26" | "2025-06-18")
                ) {
                    init["protocolVersion"] = p["protocolVersion"].clone();
                }
                init.to_string()
            }
            "ping" => "{}".to_owned(),
            "tools/list" => self.list.to_string(),
            "tools/call" => {
                if p["name"] != self.list["tools"][0]["name"] {
                    return Ok(Some(error(id, -32602, "Unknown tool")));
                }
                let args = p
                    .get("arguments")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                self.check.call1(py, (args,))?.extract::<String>(py)?
            }
            _ => return Ok(Some(error(id, -32601, "Method not found"))),
        };
        // id and out are JSON-encoded, never raw values supplied by the client.
        Ok(Some(format!(
            r#"{{"jsonrpc":"2.0","id":{id},"result":{out}}}"#
        )))
    }
}

#[pyfunction]
pub fn serve(py: Python<'_>, tools: &str, init: &str, check: Py<PyAny>) -> PyResult<()> {
    let parse = |s: &str| {
        serde_json::from_str(s)
            .map_err(|_| pyo3::exceptions::PyValueError::new_err("Invalid MCP schema"))
    };
    let server = Server {
        list: parse(tools)?,
        init: parse(init)?,
        check,
    };
    let mut input = io::BufReader::new(io::stdin());
    let mut output = io::BufWriter::new(io::stdout());
    let mut buf = Vec::new();
    while py.detach(|| receive(&mut input, &mut buf))? > 0 {
        py.check_signals()?;
        if let Some(response) = server.respond(py, &buf)? {
            py.detach(|| -> io::Result<()> {
                writeln!(output, "{response}")?;
                output.flush()
            })?;
        }
    }
    Ok(())
}
