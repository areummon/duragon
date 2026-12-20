# Security policy

## Supported versions

Only the [latest release](https://github.com/areummon/duragon/releases/latest) gets security fixes.

## Reporting a vulnerability

Report it privately with [Report a vulnerability](https://github.com/areummon/duragon/security/advisories/new) on GitHub. Do not open a public issue.

Include the version, your platform, and steps to reproduce. Duragon is a one-person project. I aim to reply within a week.

## In scope

- **API key storage and Veil.** Keys are stored in `credentials.json`. Veil masks emails and keys before text leaves the machine. Report keys that are stored with loose permissions, logged, or sent unmasked.
- **Notes leaving the machine unexpectedly.** Note text should only go to the backend you chose, for the job you chose.
- **The web fetcher.** `web_fetch` is meant to block requests to private and local addresses (SSRF). Report any way around it, including through redirects.
- **External CLIs and ACP commands.** Duragon runs `claude`, `codex`, `agy` and a custom ACP command. Report any way to make it run something you did not configure.
- **The Flatpak host-spawn permission.** The Flatpak runs those CLIs on the host through `flatpak-spawn --host`. Report any way to abuse that permission.
- **The `--notes-mcp` server.** It exposes notes and web tools to the CLIs. Report access beyond what a job needs.
- **Prompt injection from fetched web content.** Report cases where fetched text makes the AI call tools or read notes in ways the user did not ask for.

## Out of scope

- Problems in the AI CLIs or providers themselves.
- Attacks that need local access to an unlocked account, since notes are stored unencrypted.
- The unsigned-build warnings from Windows SmartScreen and macOS Gatekeeper.
