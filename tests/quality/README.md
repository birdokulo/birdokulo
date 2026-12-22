# The quality test set

Questions with answers known beforehand, one JSON object per line; `scripts/quality.py` asks them and says how many
are answered right (`docs/quality.md`).

- `berlin.jsonl`: answered with an index and a geo file from the Berlin extract alone; run in CI.
- `germany.jsonl`: needs the data of all of Germany.

| Field | What |
|---|---|
| `group` | what the question tests; the script counts per group |
| `q` | a text to search, or |
| `at` | a point `[lat, lon]` to locate |
| `near` | for `q`: `[lat, lon, metres]` – the first answer must lie within |
| `has` | for `q`: parts of the first answer's label, all of them |
| `areas` | for `at`: fields and their values, as `areas` of `/api/v1/locate` has them; `null`: none may be claimed |
| `address` | for `at`: how the nearest address's label starts |
| `protected`, `object` | for `at`: a protected area's name, a named object nearby |
| `own` | true: only birdokulo understands the question (or answers this part); left out of a comparison |

Add a question when an answer was wrong: write down what is right (from a map, a sign, an official list – not from
birdokulo's own answer), then make it pass. The questions were written for this set; they hold no data of others.
