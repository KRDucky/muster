# Local development

Prerequisites: Bash, Docker with Compose v2, rustup, Node.js 26 (CI version), npm and OpenSSL. Install cargo-audit with `cargo install cargo-audit --locked` before running dev-test.

From the repository root:

- `bash scripts/dev-setup.sh`: preserve or create local credentials, start PostgreSQL, build the Rust server and install frontend dependencies.
- `bash scripts/dev-start.sh`: start PostgreSQL and run the backend and Vite frontend in one terminal. Ctrl+C stops the application processes, not PostgreSQL.
- `bash scripts/dev-stop.sh`: stop PostgreSQL without deleting its volume. Stop the foreground dev session first.
- `bash scripts/dev-test.sh`: run core local checks. PostgreSQL integration tests are run separately in backend CI.

The default backend address is http://127.0.0.1:8780. Vite prints its address. The frontend still uses mock services; starting both processes does not connect them.

The scripts use the current Docker context if accessible, otherwise try sudo Docker. Keep using the same Docker daemon for a given database. Existing .env files are retained; restore missing credentials from your backup if a database already exists. Each independent database has a separate instance identity. Never commit .env files.

Run setup again after dependency changes. The scripts do not install OS packages or change Docker socket permissions.
