# Model Setup

All bots run on **KataGo** (CPU build) via GTP, one subprocess per bot game, managed by the game server. Two neural nets are loaded:

- **Standard net** — `kata1-b18c384nbt` — strong, and small enough to search on a CPU. No human influence.
- **Human style net** — `b18c384nbt-humanv0` — trained to predict human moves by rank and historical era.

```
katago gtp -model kata1-b18c384nbt.bin.gz -human-model b18c384nbt-humanv0.bin.gz -config configs/[spirit].cfg
```

`scripts/download_nets.sh` fetches both. Any KataGo net can stand in for the standard one (`STANDARD_NET_URL`); a larger net is stronger per visit and slower per move.

The files in [`configs/`](../configs/) are the source of truth. This page explains what the settings do and what each spirit uses.

---

## Key Parameters

| Parameter | Effect |
|---|---|
| `maxVisits` | Positions searched per move. The main dial for both strength and time per move |
| `numSearchThreads` | Search threads. Fastest when equal to the number of CPU cores (measured: 4 threads beat 8 on a 4-core machine) |
| `humanSLProfile` | Whom to imitate: `proyear_1800`–`proyear_2023` (pros of that year), `rank_20k`–`rank_9d`, or `preaz_…` (ranks before AI-era openings) |
| `humanSLChosenMoveProp` | Must be `1.0` for the profile to affect play. With only `humanSLProfile` set, KataGo loads the profile but still chooses its own move |
| `humanSLChosenMovePiklLambda` | How much utility a human move may lose before it is suppressed. Lower = stronger, less human |
| `chosenMoveTemperatureEarly` / `chosenMoveTemperature` | Randomness in the chosen move, early in the game and later. A high value for the whole game makes play erratic, not stylish |
| `winLossUtilityFactor` | Weight given to winning. Range 0–1; KataGo refuses to start outside it |
| `staticScoreUtilityFactor` | Weight given to the point margin. Range 0–1; KataGo refuses to start outside it |
| `rootNoiseEnabled` | Adds noise to the search — more unexpected candidate moves |

---

## The nine

Five spirits take their style from the human net, with KataGo's search keeping the moves sound (the recipe from KataGo's `gtp_human9d_search_example.cfg`). Four are KataGo's own play, shaped by search depth, utility weights and randomness.

| Spirit | Profile | Visits | Temperature early → late | Win / score weight | Noise |
|---|---|---|---|---|---|
| 🕊️ Crane — The Classicist | pros of 1955 | 60 | 0.50 → 0.20 | 1.0 / 0.3 | no |
| 🐉 Dragon — Living Go | pros of 1960 | 60 | 0.70 → 0.25 | 1.0 / 0.3 | no |
| 🦅 Eagle — The Moyo Artist | pros of 1980 | 60 | 0.70 → 0.25 | 1.0 / 0.1 | no |
| 🦁 Lion — The Territorial Builder | pros of 1975 | 50 | 0.50 → 0.20 | 0.3 / 1.0 | no |
| 🕷️ Spider — The Trickster | 5 dan, pre-AI | 40 | 0.85 → 0.50 | 1.0 / 0.3 | yes |
| 🦐 Mantis Shrimp — The AI Disciple | none | 150 | 0.50 → 0.10 | 1.0 / 0.1 | no |
| 🦗 Praying Mantis — The Blood Warrior | none | 80 | 0.80 → 0.20 | 1.0 / 0.05 | yes |
| 🐦‍⬛ Crow — The Ko Monster | none | 80 | 1.00 → 0.30 | 1.0 / 0.2 | yes |
| 🐆 Jaguar — The Endgame Assassin | none | 40 → 400 | 1.20 → 0.10 | 1.0 / 1.0 | no |

Notes on intent:

- **Crane, Dragon, Eagle, Lion** — the era does the work. Mid-century pros open on the 3-4 point and extend; pros around 1980 build frameworks from the star points; none of them invade at 3-3 early, which is the signature of AI-era play. Lion adds a heavy score weight, so it keeps taking concrete profit.
- **Spider** — an amateur 5 dan profile with a higher tolerance (`lambda` 0.15) for moves the search mildly disapproves of, more randomness and root noise. The odd early moves are the point.
- **Mantis Shrimp** — no human net and the deepest search of the nine. The absence of `humanSLProfile` is the configuration.
- **Praying Mantis** — almost no weight on the score, so it does not collect safe points.
- **Jaguar** — the server raises `maxVisits` as the game goes on (40, then 80 from move 40, 200 from move 80, 400 from move 120; `src/katago/jaguar.rs`), while KataGo decays the temperature. Casual early, exact late.
- **Crow** — intended to seek out ko fights. That needs move selection outside KataGo and is not built: `src/katago/crow.rs` is a placeholder, and Crow currently differs only by randomness and noise.

---

## Tuning for your machine

The visit counts are sized for a 4-core CPU. Measured on a 4-core 2.3 GHz cloud machine with both nets above, the human-style spirits answer in roughly 4–10 seconds and Mantis Shrimp in 10–12; the first move of a game is the slowest, and a browser on the same machine slows it a little. Each spirit also has a minimum pause (`min_think_time` in `src/spirits/mod.rs`).

- More cores: raise `numSearchThreads` to match, then raise `maxVisits`.
- Keep the human-style spirits at 30–40 visits or more: below that the search has too few evaluations to filter human moves.
- Post-game review (`configs/analysis.cfg`) analyses every position of the game in one batch at 4 visits each — about 55 seconds for a 180-move game on that machine. Raise it for a sharper "best move".
- Every spirit is still far stronger than a casual player. Strength is not yet a separate setting; the levers for it are the human net's rank profiles (`rank_15k` … `rank_9d`) and a larger `humanSLChosenMovePiklLambda`.

Memory: about 1.1 GB with both nets loaded for one game.
