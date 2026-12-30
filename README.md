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

Needs podman or docker, and an x86-64 CPU with AVX2. The first run downloads the two nets (~200MB):

```bash
./run-local.sh
# http://localhost:3000
```

To share it, put any HTTPS tunnel in front of port 3000, for example `cloudflared tunnel --url http://localhost:3000`.

- **Against a spirit:** choose one, choose a board size and a stone, Begin. A spirit takes a few seconds per move on a 4-core machine; Zhìyǎn (Mantis Shrimp) searches deepest and takes longest.
- **Against a friend:** "play a friend" makes a room link to share. No engine involved.
- **Pass and play:** click the title.

One bot game runs at a time: starting a new one ends the game in progress.

`MOCK=1 ./run-local.sh` swaps KataGo for an instant random-move engine and needs no nets.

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
