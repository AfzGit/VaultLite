# Security policy

VaultLite serves a read-only vault browser on `127.0.0.1` by default. `--lan` / the launcher checkbox is the only way to bind `0.0.0.0`; it prints a warning and keeps `/api/*` restricted to loopback, POST, and the per-session token. Read routes remain unauthenticated in LAN mode, so only enable it on trusted local networks.

Do not change the default bind address or relax the `/api/*` guards without an explicit, documented opt-in (the API guard is exercised by the property and HTTP route tests). Report vulnerabilities privately through GitHub's **Report a vulnerability** feature; include the affected version, platform, impact, and reproduction steps, and never include private vault contents.
