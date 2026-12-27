# Security policy

VaultLite serves the vault browser on `127.0.0.1` by default; vault mutations are disabled only with `--read-only` or the launcher checkbox. `--lan` / the launcher checkbox is the only way to bind `0.0.0.0`; it prints a warning and keeps `/api/*` restricted to loopback, POST, and the per-session token. Read routes are unauthenticated in LAN mode, so enable LAN access only on trusted local networks.

Do not change the default bind address or relax the `/api/*` guards without an explicit, documented opt-in. Report vulnerabilities privately through GitHub's **Report a vulnerability** feature; include the affected version, platform, impact, and reproduction steps, and never include private vault contents.
