# 0016: SurrealDB on a host of its own, over the tailnet

- **Status:** accepted
- **Date:** 2026-11-29
- **Amends:** 0014 (its 2026-11-27 amendment, "sharing EoC's index and door") and 0015 (backups)

## Context

Since the ADR 0014 amendment, Cairn has used EoC's `index` container on the same VPS (Lightsail), over a private Docker network, `eoc-cairn-index`. The author is moving SurrealDB off that VPS to a database host of its own on Oracle Cloud. It runs pay as you go, so an idle database isn't reclaimed and it stays up past the free limits. Both machines are on the same tailnet, and it's reached by its tailnet name. The author sets up and runs that host; this repository only has to be ready for it.

Decisions the author made on 2026-11-29:

1. **Plain HTTP over the tailnet.** WireGuard encrypts the traffic between the two machines, and Cairn adds no TLS of its own.
2. EoC moves off root to a namespace-level user, its own change in its repository. Cairn already uses a database-level user.
3. The move gets a runbook (below, and `docs/deploy.md`, "Moving to the database host").

## Decision

- **`SURREAL_URL`** in `deploy/cairn.env` holds the host's address. The repository ships it **blank**, there and in `config/cairn.toml` (amended 2026-12-01: it used to name a host; this repository is public). Each deployment fills it in with `http://<database host>:8000`, normally the host's MagicDNS name on the tailnet. Cairn refuses to start while both are blank.
- **`cairn` joins no EoC network.** `compose.eoc.yaml` no longer joins `eoc-cairn-index` or sets `SURREAL_URL`. `cairn` reaches the database host through its `default` network and the VPS's own Tailscale, which runs on the host, not in a container. CI's network check now expects `cairn` on `{default, gateway}` only. The sign-in still joins only `eoc-cairn-door`, and the gateway still joins no EoC network.
- **Never a SurrealDB address on the open Internet.** Credentials go with every request over plain HTTP. On the database host, SurrealDB listens for the tailnet only, port 8000 stays closed in the cloud firewall (Oracle's security list), and Tailscale's ACLs let only the VPS (and the operator) reach it.
- **Backups** (`deploy/backup.sh`) run `surreal export` in a throwaway `surrealdb/surrealdb:v4.0.1` container (`SURREAL_IMAGE`) against `SURREAL_URL`, instead of `docker compose exec index`. Still as Cairn's own user, still `--users false`. The `EOC` variable is gone.
- **Init and restore** run `surreal sql` in a throwaway container against `SURREAL_URL`, never on the checkout or on the database host's own disk, for the same `history.txt` reason as before.
- **Version:** the host stays on SurrealDB 4.0.1, the same as EoC's `surrealdb` crate. `make test-live` is still the check before raising it.

## Consequences

- Each Surreal call now crosses a WAN link. The 30-second request limit on the Surreal transport (`hosts/server`) stays. Invariant 1 is unaffected: captures are committed to the SQLite spool before any Surreal call, and the consumer retries while the host or the tailnet is down (tried with SurrealDB stopped on one machine; across the two machines, only normal running and restarts of `cairn` so far, from 1 Dec 2026).
- The VPS depends on Tailscale for the database. If Tailscale on the host stops, captures spool up, nothing is lost, and the API's reads fail until it's back.
- `extra_hosts: host.docker.internal` stays, only for a SurrealDB on the same host (standalone).
- The old `eoc-cairn-index` network and EoC's `index` volume are left for the operator to remove after the move. The volume holds the last copy of Cairn's data that isn't in a bucket until the restore on the new host has been checked.

## Runbook: moving Cairn's namespace

Steps in `docs/deploy.md`, "Moving to the database host": a final backup from the old `index`, init on the new host, restore as Cairn's user, switch `SURREAL_URL`, `make vps-up`, then check.
