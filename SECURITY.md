# Security policy

VaultLite serves a read-only vault browser on `127.0.0.1` by default. LAN access (`0.0.0.0`) is available only through an explicit opt-in (`--lan` or the launcher checkbox), prints a warning, and keeps `/api/*` controls restricted to loopback clients; read routes remain unauthenticated, so only enable it on trusted local networks.

Please report security issues privately through GitHub's **Report a vulnerability** feature rather than opening a public issue. Include the affected version, platform, impact, and reproduction steps. Do not include private vault contents.

Please do not change the default bind address to `0.0.0.0` without adding an explicit, documented opt-in and appropriate access controls.
