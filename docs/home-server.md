# Use a home server for her thinking

Raphael's chat model takes about 1.6 GB of RAM and 3.4 GB of graphics memory on your PC. Another computer at home can run it instead. When that computer is off or can't be reached, your PC answers as before. Her voice always runs on your PC.

Set it up in **Raphael Studio → Server**. The tab shows the commands below with your server's address filled in.

## What you need

- A computer at home that stays on, with an NVIDIA card of 4 GB or more. It works without one, but replies are slower.
- For the SSH tunnel (recommended): Linux with systemd, such as Ubuntu, and its SSH server (`sudo apt install openssh-server`).
- About 6 GB of free disk space there.

## SSH tunnel (recommended)

Ollama has no password of its own, so the setup keeps it closed to the network. Raphael reaches it through an encrypted SSH connection that she opens and keeps open.

1. In Studio → Server, fill in the address (a name or IP) and your user name on the server.
2. Let your PC sign in with a key. In PowerShell:

   ```powershell
   ssh-keygen -t ed25519
   Get-Content "$env:USERPROFILE\.ssh\id_ed25519.pub" | ssh you@homeserver "mkdir -p ~/.ssh && cat >> ~/.ssh/authorized_keys && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
   ```

   Skip the first line if you already have a key. Raphael can't type a passphrase: leave it empty, or load the key into Windows' `ssh-agent`. The first connection asks whether to trust the server. Answer `yes`.
3. Set the server up. The script installs Ollama in your home folder, starts it with the computer and downloads her models. It needs no administrator rights, except one `sudo` line that it prints if it can't turn on starting at boot itself.

   ```powershell
   scp packaging\homeserver\setup.sh you@homeserver:raphael-setup.sh
   ssh you@homeserver "bash raphael-setup.sh"
   ```

4. Press **Test connection**. Then turn on **Use a home server**, press **Save**, then **Restart Raphael**.

**Two addresses for one server** (a network cable and Wi-Fi): put the faster one first. She tries them in order and returns to the first when it answers again. SSH saves the server's key under one address, so enter that address as **More → Host key name**.

**SSH on another port, or a particular key:** add an entry for the server to `%USERPROFILE%\.ssh\config` and use its `Host` name as the address.

## Direct

For a Windows or Mac computer, or an Ollama you already run. Nothing protects it: anyone on your network can use that Ollama, and your conversations cross the network unencrypted. Use it only on a network you trust, and never open the port to the internet.

1. Install [Ollama](https://ollama.com) there, set the environment variable `OLLAMA_HOST` to `0.0.0.0` and restart Ollama. Allow port 11434 in that computer's firewall, for private networks only.
2. Give it her models:

   ```
   ollama pull qwen3.5:4b
   ollama pull nomic-embed-text
   ollama show --modelfile qwen3.5:4b > text.Modelfile
   ```

   In `text.Modelfile`, delete the second line that starts with `FROM` (the vision part), then:

   ```
   ollama create qwen3.5-text:4b -f text.Modelfile
   ```

3. In Studio → Server choose **Direct**, fill in the address, press **Test connection**, then save and restart.

## When the test fails

| It says | Do this |
|---|---|
| This PC hasn't met the server yet | Run `ssh you@homeserver` once in a terminal and answer `yes` |
| It didn't accept this PC's key | Repeat step 2 |
| The key isn't the one this PC knows | If you reinstalled the server, run the `ssh-keygen -R` line it shows. Otherwise something else is answering at that address: don't connect |
| SSH works, but no Ollama answers | Run the setup script, or check **Ollama port** (the script uses 11435) |
| Her chat model isn't there yet | Run the setup script again. If you changed her chat model in the Agent tab, pull that one on the server too |

## Settings in config.toml

Studio writes `[ollama.remote]` in `%APPDATA%\ChibiAgent\config.toml`. The other keys are described in the shipped `config.toml`: `num_gpu` (put every layer on the card when Ollama's estimate is too careful), `keep_alive`, `local_port` and `probe_s`.
