# Third-party software, models and data

Echo Aide itself is licensed under [GPL-3.0-only](LICENSE). It is not connected with, or endorsed by, the companies whose services and products it works with; their names and marks only tell which service is meant.

## Built into the program

| What | Licence |
|---|---|
| Icons drawn after [Lucide](https://github.com/lucide-icons/lucide), partly from Feather | ISC, MIT |
| A short Ukrainian phrase for speech recognition, synthesized with the Piper voice `uk_UA-ukrainian_tts-medium`: [how it was made](crates/echo-voice/assets/README.md) | CC0 by the model card; the voices' datasets are Apache-2.0 |

Rust libraries. Full texts: [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).

| Library | Version | Licence |
|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| annotate-snippets | 0.12.18 | MIT OR Apache-2.0 |
| anstyle | 1.0.15 | MIT OR Apache-2.0 |
| base64 | 0.23.1 | MIT OR Apache-2.0 |
| base64ct | 1.8.3 | Apache-2.0 OR MIT |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| bytes | 1.12.2 | MIT |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| core_detect | 1.0.0 | MIT/Apache-2.0 |
| der | 0.8.3 | Apache-2.0 OR MIT |
| encoding_rs | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| encoding_rs_io | 0.1.8 | MIT OR Apache-2.0 |
| granit-parser | 3.1.1 | MIT OR Apache-2.0 |
| http | 1.6.0 | MIT OR Apache-2.0 |
| httparse | 1.10.1 | MIT OR Apache-2.0 |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| multiversion_no_op | 1.0.0 | Apache-2.0 OR MIT |
| native-tls | 0.2.18 | MIT OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| pem-rfc7468 | 1.0.0 | Apache-2.0 OR MIT |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 |
| proc-macro2 | 1.0.109 | MIT OR Apache-2.0 |
| pulldown-cmark | 0.13.6 | MIT |
| quick-xml | 0.43.0 | MIT |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| regex | 1.13.2 | MIT OR Apache-2.0 |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 |
| schannel | 0.1.31 | MIT |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| serde-saphyr | 3.2.0 | MIT OR Apache-2.0 |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 |
| smallvec | 1.16.7 | MIT OR Apache-2.0 |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| unicase | 2.10.0 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 |
| ureq | 3.6.0 | MIT OR Apache-2.0 |
| ureq-proto | 0.7.2 | MIT OR Apache-2.0 |
| utf8-zero | 0.8.1 | MIT OR Apache-2.0 |
| webpki-root-certs | 1.0.12 | CDLA-Permissive-2.0 |
| windows | 0.62.2 | MIT OR Apache-2.0 |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 |
| windows-core | 0.62.2 | MIT OR Apache-2.0 |
| windows-future | 0.3.2 | MIT OR Apache-2.0 |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 |
| windows-result | 0.4.1 | MIT OR Apache-2.0 |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zmij | 1.0.23 | MIT |

## Downloaded only when you choose them

Echo does not contain these. They come from their own publishers and run as separate programs.

| What | From | Licence |
|---|---|---|
| llama.cpp | [ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp) | MIT |
| whisper.cpp | [ggml-org/whisper.cpp](https://github.com/ggml-org/whisper.cpp) | MIT |
| NVIDIA CUDA libraries, inside the CUDA builds of the two above | NVIDIA | NVIDIA CUDA Toolkit EULA |
| Piper | [rhasspy/piper](https://github.com/rhasspy/piper) | MIT; includes eSpeak NG, GPL-3.0 |
| Whisper large-v3-turbo | [ggerganov/whisper.cpp](https://huggingface.co/ggerganov/whisper.cpp), model by OpenAI | MIT |
| Parakeet TDT 0.6B v3 | [ggml-org/parakeet-GGUF](https://huggingface.co/ggml-org/parakeet-GGUF), model by [NVIDIA](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) | CC-BY-4.0 |
| Qwen2.5 1.5B Instruct | [Qwen](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF) | Apache-2.0 |

Voices from [rhasspy/piper-voices](https://huggingface.co/rhasspy/piper-voices). The licence is that of the recordings a voice was trained on, as its model card names it:

| Voice | Licence |
|---|---|
| Tetiana, Mykyta, Oleksa, Lada (uk) | Apache-2.0 |
| ukrainian_tts (uk) | CC0 |
| Kristin (en) | public domain |

## Online services

Weather and place names: [Open-Meteo](https://open-meteo.com/) (CC-BY-4.0). Map search: Nominatim, data by [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors (ODbL). Map tiles: Esri, whose attribution is shown on the map. Prices: CoinGecko. Exchange rates: National Bank of Ukraine, PrivatBank and [ExchangeRate-API](https://www.exchangerate-api.com) (open.er-api.com). News: the public RSS feeds of the publishers. Speed test: Cloudflare. Each has its own terms.
