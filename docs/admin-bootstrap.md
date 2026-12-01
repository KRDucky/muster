# Initial administrator

Start the development PostgreSQL service using `bash scripts/dev-setup.sh`.
From the repository root, run:

    bash scripts/create-admin.sh

Enter a username and confirm a password of at least 15 characters. The
script reads the password without terminal echo and passes it through stdin,
not a command-line argument or environment variable. Do not run the script
with shell tracing enabled.

The server migrates the database and creates the account and its Argon2id
credential in one transaction. It does not start an HTTP listener or require
media storage to be available. Concurrent bootstrap attempts are serialized
by a database lock. An existing instance administrator prevents bootstrap;
this is not an administrator recovery or password reset command.

For packaged deployments, the server executable accepts `create-admin` and
reads two newline-delimited values from a non-terminal stdin: username and
password. Supply them from a secure local prompt or secret provider, not
literal shell commands containing a real password.

The desktop bearer API supports login, current user and logout. Use TLS for
remote access. Browser cookie authentication, administrator recovery and
the administration WebUI are not implemented yet.
