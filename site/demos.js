// Written by film/join.py.
const DEMOS = {
  "alone": {
    "steps": [
      {
        "name": "Open Grapho",
        "at": 0,
        "note": "From the Dock"
      },
      {
        "name": "You draw",
        "at": 2,
        "note": "And circle what goes wrong"
      },
      {
        "name": "Give it to your agent",
        "at": 39.43,
        "note": "Copy, paste, ask"
      },
      {
        "name": "It draws back",
        "at": 56.1,
        "note": "The fix, in blue"
      }
    ]
  },
  "watch": {
    "steps": [
      {
        "name": "You draw",
        "at": 0,
        "note": "A few boxes"
      },
      {
        "name": "Your agent follows",
        "at": 15.16,
        "note": "Claude or Codex"
      },
      {
        "name": "You type",
        "at": 20.76,
        "note": "Right on the board"
      },
      {
        "name": "It draws back",
        "at": 28.98,
        "note": "You keep it or dismiss it"
      }
    ]
  },
  "talk": {
    "steps": [
      {
        "name": "You talk and draw",
        "at": 0,
        "note": "On the paper, and it draws back"
      },
      {
        "name": "Go full screen",
        "at": 14.56,
        "note": "Draw on screen, or press S"
      },
      {
        "name": "Talk over any app",
        "at": 17.61,
        "note": "Circle it and say it"
      },
      {
        "name": "It draws back",
        "at": 26.92,
        "note": "Press Space to click through"
      }
    ]
  }
}
const FACTS = [
  [
    "You say “one green button right here”",
    "“here” at 13.2 s, most likely p8"
  ],
  [
    "You draw the button",
    "p8  pen  #147A63  149 × 55 at 224, 333"
  ],
  [
    "You circle something on screen",
    "circle  center 240, 639  screen 1470 × 956"
  ],
  [
    "The agent draws",
    "arrow 570 639 448 639"
  ]
]
const LINES = {
  "alone": [
    {
      "text": "Read my Grapho sketch on this Mac.\n~/.local/share/local-voice/sketches/checkout/brief.json\nSee paper-001.png for the drawing.\nUse drawing.json for corrections. Ask if my intent is unclear.",
      "at": 42.33,
      "for": 0
    },
    {
      "text": "Why are customers charged twice? Draw the fix.",
      "at": 43.33,
      "for": 6.57
    },
    {
      "text": "The worker retries after 5 s while Stripe takes 8, so send an idempotency key.",
      "at": 57.9,
      "for": 0
    }
  ],
  "talk": [
    {
      "text": "Nobody finds this one. Make it bigger.",
      "at": 19.22,
      "for": 3.1
    },
    {
      "text": "Changed: button text 13 → 22 px, more padding. Reload to see.",
      "at": 30.82,
      "for": 0
    }
  ]
}
const TRUTH = "No, they’re simulations. The desktop, the apps in it and the agent’s replies are staged. They play at normal speed. Claude takes as long to answer as it did in timed runs on a Mac, with Sonnet 5.6 at low effort in an open chat. Follow picks its own settings. The third film follows one of those runs, with Claude’s own notes. In that run, the spoken words were sent as text. The exact marks are staged in the first two films, and their places in all three. The Grapho window and toolbars are mostly pictures of the real app, with some buttons and menus redrawn and the trash can left out, and each film shows something Grapho can do. In the first and third films, Grapho is connected to Claude Code. In the third, turning on caption sharing and the names of circled controls happens off camera. In the app, circled names can only be turned on once the full screen is open, and macOS asks for permission."
