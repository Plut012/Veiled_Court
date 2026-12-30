# Veiled Court

Play Go against nine spirits, each with a different philosophy and playing style.

## The Nine

| Spirit | Name | Nature |
|--------|------|--------|
| 🕊️ Crane | Tsuru | Each move placed as if it were the last |
| 🦅 Eagle | Garuda | The territory is the sky |
| 🦁 Lion | Sekhmet | Was here before you arrived |
| 🦗 Praying Mantis | Cǎotáng | Stillness. Then not. |
| 🕷️ Spider | Anansi | The web was finished before you noticed the thread |
| 🐦‍⬛ Crow | Morrígan | Takes something small. Returns for the rest. |
| 🐆 Jaguar | Balam | What you cannot see is most of what is there |
| 🐉 Dragon | Ryūjin | Older than the board. Older than the game. |
| 🦐 Mantis Shrimp | Zhìyǎn | Sees colors you cannot name |

## Stack

One server, one container, no GPU.

- **Server:** Rust + Axum. Serves the frontend, runs bot games over a WebSocket, and relays friend rooms.
- **Engine:** KataGo's CPU build, one process per bot game, with two nets: a standard net and the human-style net that gives five of the spirits their era.
- **Frontend:** Vanilla HTML/CSS/JS, canvas board renderer.

## Play

Needs podman or docker, and an x86-64 CPU with AVX2.

```bash
./run.sh
```

It gathers the two nets on the first run (~200MB), builds, and shows the link:

```
  ❖  V E I L E D   C O U R T

  · the nets are here
  · building what changed…
  · built in 4s

  ✦ the court is open   →   http://localhost:3000

  ctrl+c closes the court

  ◦ Garuda takes the board · 19×19 · you play black
      1  you      Q16
      2  Garuda   D4      4.2s
```

| | |
|---|---|
| `./run.sh` | open the court and follow its log; ctrl+c closes it |
| `./run.sh -d` | leave it running in the background |
| `./run.sh stop` | close a court left running |
| `PORT=8080 ./run.sh` | serve on another port |
| `MOCK=1 ./run.sh` | random-move engine: instant, no nets, no review |

To share it, put any HTTPS tunnel in front of the port, for example `cloudflared tunnel --url http://localhost:3000`.

- **Against a spirit:** choose one, choose a board size and a stone, Begin. On a 4-core machine a spirit takes roughly 4–10 seconds per move; Zhìyǎn (Mantis Shrimp) searches deepest and takes 10–12. The game ends when both sides pass in a row, and KataGo scores the board, so dead stones need not be captured first. If you pass and the spirit still sees something to gain, it plays on. Resigning ends it at once.
- **Against a friend:** "play a friend" makes a room link to share. No engine involved; count the territory together.
- **Pass and play:** click the title.

One bot game runs at a time: starting a new one ends the game in progress.

## Tuning

Each spirit is a file in [`configs/`](configs/). `maxVisits` is how hard it searches (and how long it takes); `numSearchThreads` should match the machine's core count. See [`docs/model_setup.md`](docs/model_setup.md).

## Tests

```bash
cargo test
```

## Docs

See [`docs/`](docs/) for architecture, deployment, spirit roster, theming, and KataGo configuration.

## License

Built with Claude Code
