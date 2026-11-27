# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A small Rust CLI that runs against a multi-tenant Odoo Postgres server (one database per client). It iterates over **every** non-template database on the server and either flags Odoo modules for upgrade or checks that a column exists.

## Build

```
cargo build        # local check build
./build.sh         # release build for deployment -> dist/upgrade_modules
```

The deployment target is Ubuntu 20.04. `build.sh` compiles inside a podman container built from `Containerfile` (Ubuntu 20.04 + stable Rust) so the binary links against glibc 2.31 and `libssl.so.1.1`; a binary built on a newer host will not run there. It uses `cargo build --release --locked`, so `Cargo.lock` must be up to date, and writes to `target/ubuntu20.04` to keep container artifacts apart from host ones. `./build.sh --rebuild-image` rebuilds the image (e.g. to pick up a newer Rust).

There are no tests and no lint configuration.

## Usage

```
upgrade_modules <module1,module2,...>      # upgrade mode
upgrade_modules test <field> <table>       # test mode
```

- **Upgrade mode**: for each database, runs `UPDATE ir_module_module SET state='to upgrade' WHERE name=$1 AND state='installed'` for each comma-separated module name (zero rows affected is reported as `OMITIDO`). It only sets the flag; the upgrade happens when Odoo loads that database's registry after a restart, which for most databases means the first HTTP request — so the full flow is upgrade mode, restart Odoo, then test mode. A failed update is retried once.
- **Test mode** (first argument is literally `test`): for each database, does an HTTP GET to `https://<db_name>.api.aquasonic.io/web/login` (to make Odoo load that database's registry), then runs `SELECT <field> FROM <table> LIMIT 1` and reports OK or a missing-column error.

Arguments are read with `unwrap()`, so missing arguments panic rather than print usage. Per-database failures (connection, HTTP, SQL) are reported and the loop continues; a final line lists the databases with errors. The exit code is 0 either way.

## Architecture notes

- `src/db.rs` owns all connection concerns. Credentials are read from a hardcoded path, `/var/local/communication/db.ini`, section `[database]`, keys `host`, `db_user`, `db_password`, and optional `db_port` (default `5432`). Connections use `NoTls`.
- `db::list_databases()` connects to the `postgres` database and reads `pg_database`, excluding templates and `postgres` itself. `db::connect(name)` re-reads the INI file and builds a new r2d2 pool per database.
- `src/main.rs` is the whole control flow: parse args, list databases, loop.

## Things to be careful about

- Running the binary in upgrade mode writes to every client database on whatever server `db.ini` points at. There is no dry-run flag or database filter — do not run it to "try it out".
- In test mode, `field` and `table` are interpolated into the SQL string with `format!` (identifiers cannot be bound parameters), so they must be trusted input.
- The database name doubles as the client's subdomain in the test-mode URL.
- User-facing messages and most comments are in Spanish; keep new ones consistent.
