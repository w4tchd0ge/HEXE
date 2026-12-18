---
title: Connect a model to the Apprentice
description: Point the Apprentice at a local or remote model server, and set what it may send, remember and observe.
sidebar:
  order: 55
---

You will connect the Apprentice's built-in prompt line to a model server, preferably one on your own machine, and set which of its sends need your approval, what it remembers and whether it watches your traffic.

![Settings, Apprentice section, in the example project: Confirm sends set to mutations, Confirm checks on, Send timeout 30 s; under Built-in model, Model endpoint and Model unset, a Test connection button, Allow remote and Allow plain http off, CA file unset, Use API key off, then the answer budgets, Project memory on, Observe traffic on every 300 s, Name Recast tabs off, and a Start · Tier 1, read-only button.](../../assets/shots/tools-apprentice-settings.svg)

## Before you start

- A model server that speaks the OpenAI-compatible chat-completions API, for example a local one listening on `http://127.0.0.1:11434/v1`. HEXE calls it itself; nothing else is installed.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>e</kbd> and choose the **Apprentice** section of Settings.
2. Set **Model endpoint** to the server's base URL, for example `http://127.0.0.1:11434/v1`. It has no default: the built-in model stays off until both the endpoint and a model are set.
3. Click **[ Test connection ]**. HEXE lists the models the server offers; pick one, and it is written to **Model**. (Or type the model id yourself.)
4. If the server needs a key, turn on **Use API key** and set **API key**. The key is kept in your system keychain, or read from the environment variable `HEXE_APPRENTICE_API_KEY`; it is never written to `config.toml` and never sent over plain `http` to another machine. HEXE sends it as `Authorization: Bearer <key>`.
5. Only for a model on another machine: turn on **Allow remote**. HEXE then asks once per session, before the first prompt, and the dialog says what is uploaded. Plain `http` to another machine also needs **Allow plain http**, and the window then says the connection is unencrypted. **CA file** adds trust roots (PEM, up to 1 MiB) for a server with its own certificate authority. With a remote model, `MEMORY.md` goes with every prompt, unscrubbed.
6. Choose which in-scope sends need your approval with **Confirm sends**: `mutations` (the default: requests that change something), `all`, or `none`. **Confirm checks** (on by default) holds every `run_check` for your approval. **Send timeout** limits each agent request (30 seconds by default, 1 to 600). Out-of-scope sends are dropped whatever you choose here.
7. Optional: change the answer budgets. Out-of-range values are clamped, with a warning.

   | Setting | Default | Range | Limits |
   |---|---|---|---|
   | `answer_timeout_secs` | 120 | 10 to 1800 | Model time per answer, tool calls excluded |
   | `idle_timeout_secs` | 30 | 5 to 600 | Silence while the answer streams |
   | `max_rounds` | 8 | 1 to 32 | Model requests per answer |
   | `answer_bytes` | 16384 | 4096 to 262144 | Prose per answer |
   | `tool_result_bytes` | 8192 | 2048 to 262144 | One tool result given to the model |
   | `context_exchanges` | 6 | 0 to 64 | Earlier exchanges in the context |
   | `context_bytes` | 32768 | 8192 to 2097152 | Context per request |

8. Choose **Project memory**. The agent keeps notes about the project in `MEMORY.md` and topic files under `<project>/apprentice/memory/`. `on` (the default) lets it write and you review afterwards; `review` holds each write until you accept it; `off` turns memory off. `memory_context_bytes` (8192) caps how much of `MEMORY.md` goes with each prompt. Review versions in the Apprentice lens's `memory` view; **Revert the memory file to this version**, **Delete the memory file** and **Wipe Apprentice memory** are in the command palette and each asks first.
9. Choose whether the model observes your traffic. With **Observe traffic** on (the default), a background turn at Tier 1 reads a digest of new traffic (no bodies, no header or parameter values) every **Observe every** seconds (300 by default, 60 to 3600; 50 new requests trigger it sooner) and keeps a "Current state" section in `MEMORY.md`. It runs only with a model set and memory not `off`. **Observe remotely** must be on for a remote model to observe. Pause and resume it with **Pause or resume the Apprentice observer** in the palette or the badge in the lens's `activity` view.
10. Optional: turn on **Name Recast tabs** to let a model on your machine title Recast tabs after what each request does. The titles are marked as the Apprentice's, and **Restore automatic title** undoes one. It is never done by a remote model.

The same settings in `config.toml`:

```toml
[apprentice]
endpoint = "http://127.0.0.1:11434/v1"
model = "<model-id>"
confirm = "mutations"
confirm_checks = true
memory = "on"
observe = true
```

## Result

The endpoint applies at the next prompt. Start the Apprentice, open the window with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> and type a question: the answer streams in, and anything the model hands over arrives as cards.

## Next

- [Start the Apprentice](/docs/guides/tools/apprentice)
- [Review what the Apprentice hands over](/docs/guides/tools/apprentice-handoffs)

<!-- covers: apprentice.model.endpoint, apprentice.model.test-connection, apprentice.model.remote, apprentice.model.api-key, apprentice.model.budgets, apprentice.confirm, apprentice.confirm-checks, apprentice.send-timeout, apprentice.memory, apprentice.memory.review, apprentice.observer, apprentice.name-recast-tabs -->
