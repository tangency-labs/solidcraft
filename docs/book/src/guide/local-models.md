# Local models with the Assistant

You can use a model running on your computer, or on another computer on your
network, to work on the open design in SolidCraft's desktop Assistant. See
[Agent chat](agent-chat.md) for the panel's controls.

The steps and menu names on this page were checked with **SolidCraft 0.75.0** (the
Flatpak on Linux Mint, with Ollama on another computer). Other versions may differ.

## What you need

- Ollama, LM Studio, Rapid-MLX or dory2-metal (both for Apple Silicon Macs), or another
  OpenAI-compatible server, running on your computer or on another computer SolidCraft
  can reach.
- A model that supports **tool calling**: this lets it ask SolidCraft to read or
  change the design. On Ollama's model page, look for the **tools** tag, or run
  `ollama show <model>` and look for `tools` under capabilities. Tool support alone
  does not guarantee good results; see the table below.
- Enough graphics memory (VRAM) for the model and its context (the conversation
  and tool instructions). See the table below for sizes.
- With Ollama, a **context length** above its 4,096-token default. See
  [Give Ollama enough context](#give-ollama-enough-context).
- With the Linux Flatpak, permission to use the network. The sandbox has none by
  default. Run this, then quit SolidCraft completely and start it again:

  ```sh
  flatpak override --user io.tangencylabs.solidcraft --share=network
  ```

  See [Flatpak](agent-chat.md#flatpak) for what this permission allows.

## Set it up

1. Start your server and load or download the model you want to use. With Ollama,
   [raise the context length](#give-ollama-enough-context) too.
2. In SolidCraft, open **Preferences > Assistant**. Under **Agents**, choose
   **Add agent…**.
3. Set **Kind** to **API endpoint** and **Protocol** to **OpenAI-compatible API**.
4. Choose a **Preset**:
   - **The server is on this computer:** choose Ollama, LM Studio, Rapid-MLX or dory2-metal.
     The preset fills in the base URL, such as `http://localhost:11434/v1` for Ollama.
   - **The server is on another computer:** choose **Custom URL** and enter that
     computer's address, such as `http://192.168.1.50:11434/v1`. The server must accept
     connections from your network; Ollama listens only on its own computer until you
     set [`OLLAMA_HOST`](https://docs.ollama.com/faq).
5. Choose the **Model**. If it isn't in the list, type its full name in the box at the
   top of the list, including the tag, such as `gemma4-cad:latest`. Leave **API key**
   empty unless your server needs one.
6. Choose **Test**. **Reached: 6 models** means SolidCraft can see the server. If it adds
   **but not** and your model's name, check the name and its tag. Then choose **Add**, and
   **OK** to save your preferences.
7. Open the **Assistant** and select your endpoint and model at the top. Adding an endpoint
   does not switch the panel to it.
8. Choose permissions. **Preferences > Assistant** and the chat's permission menu use
   different names for the same three settings:

   | Preferences | Chat menu | What it does |
   |---|---|---|
   | **Ask first** | **Ask** | Asks before changes and file actions |
   | **Make edits** | **Edits** | Allows model edits, but asks before file actions and replacing the design |
   | **Do everything** | **All** | Allows actions without approval, including saving, overwriting, and replacing the design |

To check the setup, ask for something small, such as “Create a 20 mm cube.”

## Give Ollama enough context

The context has to hold SolidCraft's instructions, its tool list and your conversation.
On graphics cards with less than 24 GB of memory, Ollama
[defaults to 4,096 tokens](https://docs.ollama.com/context-length), which is too small.
In a test with SolidCraft 0.75.0, “Create a 20 mm cube.” sent about 8,200 tokens. With the
default, the same request failed with an HTTP 400 error.

SolidCraft connects through Ollama's OpenAI-compatible API, which
[can't set the context length](https://docs.ollama.com/api/openai-compatibility). Make a
copy of the model that has a larger one instead. On the computer that runs Ollama:

1. Create a file named `Modelfile` with these two lines:

   ```text
   FROM gemma4:latest
   PARAMETER num_ctx 16384
   ```

2. In the same folder, run:

   ```sh
   ollama create gemma4-cad -f Modelfile
   ```

3. In SolidCraft, choose `gemma4-cad:latest` as the model.

16,384 tokens was enough for that test. A longer conversation needs more, and a larger
context uses more memory and can be slower. While the model is loaded, `ollama ps` shows its
context length.

## Which models work?

These results were measured with the standard test (v1) in
[#4851](https://github.com/tangency-labs/solidcraft/issues/4851). The table in that
issue is the up-to-date one.

| Model | Size / quant | Passed (v1) |
|---|---|---|
| Muse Glimmer 30B | Unsloth UD-Q3_K_XL, 12.4 GB | **11/11** |
| Qwen3.8 27B | Unsloth UD-Q4_K_XL | **11/11** |
| gemma4 (latest, 7.5B) | Q4_K_M, 6.1 GB | **11/11** |
| gemma4:12b | Q4_K_M | 10/11 |
| gpt-oss:20b | MXFP4, 12.8 GB | 10/11 |
| qwen3:14b | Q4_K_M, 8.6 GB | 8/11 |
| qwen3:8b | Q4_K_M | 7/11 |
| qwen2.5:7b | Q4_K_M, 4.4 GB | 4/11 |
| qwen2.5-coder:7b | Q4_K_M, 4.4 GB | 0/11 (writes every call as text) |
| gemma3:4b | Q4_K_M | 0/11 (no tool support: HTTP 400) |
| deepseek-r1:14b | Q4_K_M | 0/11 (never calls a tool) |

For about 8 GB of graphics memory, start with `gemma4` (the default tag, 6.1 GB). With
16 GB, Muse Glimmer 30B or gpt-oss:20b also work well.

## Troubleshooting

- **The model replies with JSON or code, but nothing happens.** It is not calling
  tools well. Try another model from the results above.
- **“HTTP 400 … does not support tools.”** The model lacks tool support. Choose
  one with the **tools** capability.
- **“HTTP 400 (the prompt is longer than the context length currently available to the
  model…).”** The context is too small for SolidCraft's instructions and tools. With
  Ollama, [make a copy of the model with a larger context](#give-ollama-enough-context),
  select it, and start a new chat. If it happens later in a long conversation, a new chat
  may be enough.
- **Empty replies.** The context may be too small for the tool instructions.
  Increase the server's context size (`num_ctx` in Ollama), then try a new chat.
- **Test can't reach the server.** Check the base URL, and that the server accepts
  connections from other computers if it isn't on this one. With the Linux Flatpak, allow
  [network access](#what-you-need).
- **Slow answers.** The model may be too big for your VRAM and spilling work to
  the CPU. Try a smaller model or a smaller quantization.

## Measure a model yourself

Follow [the standard test in #4851](https://github.com/tangency-labs/solidcraft/issues/4851)
to compare your model with these results. It gives the exact prompts, starting
designs, pass rules, and a template for sharing results.
