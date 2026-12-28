# Shared core

Part of the Mac app. It works out what a drawing means, and what an agent sees. The folder and package keep their old Linux names.

The Mac app uses two pieces:

- `src/evidence*`, through the `portable` feature of this package.
- `src/reader*`, compiled into the Mac tools by path. This reads saved and open boards, serves the MCP tools and runs Follow.

The remaining files are the earlier Linux board. The Mac app doesn’t use them.

```sh
cd linux/sketch-core
cargo test --release --locked --no-default-features --features portable --lib
```
