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
upgrade_modules check                      # read-only check, writes nothing
```

- **Upgrade mode**: for each database, runs one recursive-CTE `UPDATE` that sets `state='to upgrade'` on the comma-separated modules and, mirroring Odoo's `button_upgrade`, on every installed module that depends on them (via `ir_module_module_dependency`). Only modules in state `installed` are touched; a requested module that was not marked is reported as `OMITIDO`. It only sets the flag; the upgrade happens when Odoo loads that database's registry after a restart, which for most databases means the first HTTP request — so the full flow is upgrade mode, restart Odoo, then test mode. A failed update is retried once.
- **Test mode** (first argument is literally `test`): for each database, does an HTTP GET to `https://<db_name>.api.aquasonic.io/web/login` (to make Odoo load that database's registry), and fails the database if the response is not 2xx/3xx, if any module is still in `to upgrade` / `to install` / `to remove`, or if `SELECT <field> FROM <table> LIMIT 1` errors.

- **Check mode** (first argument is literally `check`): read-only preflight. For each database it connects, reports `current_user`, verifies that user has `UPDATE` privilege on `ir_module_module`, and does the same GET to `/web/login`. If the database has pending modules the GET is skipped (reported as `AVISO`), because that request would trigger the upgrade. Keep this mode free of writes.

Arguments are read with `unwrap()`, so missing arguments panic rather than print usage. Per-database failures (connection, HTTP, SQL) are reported and the loop continues; a final line lists the databases with errors. The exit code is 0 either way.

## Architecture notes

- `src/db.rs` owns all connection concerns. Credentials are read from a hardcoded path, `/var/local/communication/db.ini`, section `[database]`, keys `host`, `db_user`, `db_password`, and optional `db_port` (default `5432`). Connections use `NoTls`.
- `db::load_credentials()` is called once in `main` and the `Credentials` are passed by reference. `db::list_databases()` connects to the `postgres` database and reads `pg_database`, excluding templates and `postgres` itself. `db::connect()` opens one plain `postgres::Client` per database — there is deliberately no connection pool, since each database gets a single short-lived connection.
- `src/main.rs` is the whole control flow: parse args, list databases, then call `upgrade_database`, `test_database` or `check_database` per database. Upgrade mode is sequential. Test and check modes run up to `MAX_PARALLEL` (4) databases at once via `run_parallel` with `std::thread::scope`, because each HTTP request can trigger a full Odoo upgrade; `test_database` returns its output lines so each database is printed in one `println!` and threads don't interleave. Output order in those modes is therefore not the database order.

## Things to be careful about

- Running the binary in upgrade mode writes to every client database on whatever server `db.ini` points at. There is no dry-run flag or database filter — do not run it to "try it out".
- In test mode, `field` and `table` are interpolated into the SQL string with `format!` (identifiers cannot be bound parameters), so they must be trusted input.
- The database name doubles as the client's subdomain in the test-mode URL.
- User-facing messages and most comments are in Spanish; keep new ones consistent.
