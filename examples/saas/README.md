# SaaS proof app

`examples/saas` is the 1.0 proof app for five batteries in one runnable iron
application:

* `iron-tenancy` — subdomain tenant resolution and a fail-closed tenant store,
  shared with the iron host and an iron controller probe;
* `iron-policy` — a `ProjectPolicy` that authorizes every project action and
  scopes list queries;
* `iron-jobs` — a durable `FileAdapter` queue with a serializable
  provisioning job that survives a restart;
* `iron-schedule` — cron cleanup and audit jobs, a file leader lease,
  persisted cursors and explicit `MissedRun` policies;
* `iron-webhooks` — signed outgoing events, inbound signature verification,
  replay protection and retry/dead-letter records.

It is a real app, not a mock: HTTP routes run through iron's mounted-router
pipeline, the batteries are the workspace crates, and the tests drive the app
through `SaasApp::call`.

## Run it

```bash
cargo run -p saas
```

The server listens on `127.0.0.1:3000` by default (`HOST` and `PORT` are
honoured). State lives in `SAAS_DATA_DIR` (default: `iron-saas-proof` under the
OS temp directory). Stop the server with Ctrl+C.

```bash
cargo test -p saas
```

## Trust boundary

This proof app does not install `iron::auth`; the auth battery lives in its
own cards. Like a service behind a gateway, tenant routes expect:

* `Host: acme.saas.test` (or `globex.saas.test`) for the tenant;
* `x-user: <actor id>` and `x-role: admin|member` for the policy actor.

The tenant id is never accepted from a body or a header other than the
resolved host. Missing or unknown tenants return 404, the disabled `closed`
tenant returns 403, and missing actor headers return 401. Internal worker
routes require `x-internal-token`. Set `SAAS_INTERNAL_TOKEN` to choose the
token; when it is unset, the server generates a random per-process token and
prints it at startup. Tests read the token from `SaasState::internal_token()`.

Seeded tenants:

| Host | Id | State |
|---|---|---|
| `acme.saas.test` | `acme` | active |
| `globex.saas.test` | `globex` | active |
| `closed.saas.test` | `closed` | disabled |

## Endpoints

| Method | Path | Access | Purpose |
|---|---|---|---|
| `GET` | `/health` | public | Liveness and tenant list. |
| `GET` | `/tenant/probe` | active tenant | Iron controller using `Context::require_tenant()`. |
| `GET` | `/projects` | tenant + actor | List the tenant's projects through `ProjectPolicy::scope`. |
| `POST` | `/projects` | tenant + actor | Create a project, authorize `Create`, enqueue the provisioning job and emit `project.created`. |
| `GET` | `/projects/{id}` | tenant + actor | Show a tenant-scoped project; other tenants get 404. |
| `PATCH` | `/projects/{id}` | tenant + actor | Rename; members only update their own projects. |
| `DELETE` | `/projects/{id}` | tenant + admin | Delete; members get 403. |
| `PUT` | `/webhooks/endpoint` | tenant + admin | Register the tenant's one endpoint (`ep_<tenant>`) with `url` and `secret`. |
| `GET` | `/webhooks/deliveries` | tenant + admin | Tenant-scoped delivery state, attempts and retry/dead-letter status. |
| `POST` | `/webhooks/deliveries/{id}/attempt` | tenant + admin | Record a delivery attempt (`status`, optional `now_ms`) and apply `RetryPolicy`. |
| `GET` | `/webhooks/events/latest` | tenant + admin | Latest signed outgoing event (`event_id`, `body`, `header`). |
| `POST` | `/webhooks/receive` | valid signature | Verify `x-webhook-signature` over the raw body, check `x-webhook-event-id`, reject replays. |
| `POST` | `/internal/jobs/drain` | internal token | Perform every waiting `default` and `maintenance` job and return outcomes. |
| `POST` | `/internal/schedule/tick` | internal token | Run one deterministic tick (`{"now": <epoch seconds>}`) and return the full report. |
| `GET` | `/internal/job-runs` | internal token | JSON-lines log written by performed jobs. |
| `GET` | `/internal/schedule-runs` | internal token | JSON-lines log written by scheduled maintenance jobs. |

Errors are JSON objects: `{"error": "..."}`. Unknown JSON fields are rejected
with 400 so a client cannot smuggle a tenant id or owner through a body.

### Example session

```bash
# Create a project as an acme member.
curl -s -X POST http://127.0.0.1:3000/projects \
  -H 'Host: acme.saas.test' -H 'x-user: bob' -H 'x-role: member' \
  -H 'content-type: application/json' -d '{"name":"Apollo"}'

# Register the acme webhook endpoint as an admin.
curl -s -X PUT http://127.0.0.1:3000/webhooks/endpoint \
  -H 'Host: acme.saas.test' -H 'x-user: alice' -H 'x-role: admin' \
  -H 'content-type: application/json' \
  -d '{"url":"https://acme.example.test/hook","secret":"whsec_acme_1234567890"}'

# Worker routes (use the token from SAAS_INTERNAL_TOKEN or the startup line).
curl -s -X POST http://127.0.0.1:3000/internal/jobs/drain \
  -H "x-internal-token: $SAAS_INTERNAL_TOKEN" -H 'content-type: application/json' -d '{}'
```

## Proof matrix

| Battery | Code | Tests |
|---|---|---|
| Tenancy | `src/lib.rs` seeds and shares `app.host().tenants` and `TenantResolver::subdomain(BASE_DOMAIN)`; `src/routes.rs` `require_tenant` maps missing/unknown/disabled tenant; `TenantProbe` uses `Context::require_tenant()` | `tenants_fail_closed_and_context_probe_sees_the_same_store`, `one_tenant_scenario_ties_all_five_batteries_together` |
| Policy | `src/policy.rs` `Role`, `Actor`, `ProjectPolicy` (`Policy::authorize` + `scope`); every project handler calls `authorize` | `policy::tests::*`, `policy_allows_members_their_own_projects_and_admins_more` |
| Jobs | `src/jobs.rs` `ProvisionProjectJob` (`JobCodec`); `src/state.rs` `FileAdapter`, `Queue`, `drain_jobs`, `job_runs`; create route enqueues | `a_queued_job_survives_a_restart_and_failures_are_observable`, `one_tenant_scenario_ties_all_five_batteries_together` |
| Schedule | `src/jobs.rs` `ScheduledCleanupJob`; `src/state.rs` `Scheduler` + `LeaderLease` + persisted `schedule.json`, `cleanup:<tenant>` with `MissedRun::RunOnce`, `audit:<tenant>` with `MissedRun::Skip`; hooks enqueue serializable jobs via `Queue::enqueue_serialized` | `missed_schedule_runs_are_explicit_and_cursors_survive_a_restart`, `one_tenant_scenario_ties_all_five_batteries_together` |
| Webhooks | `src/state.rs` `Endpoint`/`Secret`, `emit_event` (`Event::signature_header`, `InMemoryDeliveryLog::enqueue`), `receive_webhook` (`verify_header`, payload checks, `ReplayGuard`), `attempt_delivery` (`mark_in_flight` + `record_attempt` with `RetryPolicy`); `src/routes.rs` routes | `webhooks_sign_verify_reject_replays_and_isolate_tenants`, `one_tenant_scenario_ties_all_five_batteries_together` |

## Persistence and limits

* **Durable queue and scheduler**: `jobs.json`, `schedule.json`,
  `leader.json`, `job-runs.jsonl` and `schedule-runs.jsonl` live in
  `SAAS_DATA_DIR`. The restart tests reopen a second `SaasApp` on the same
  directory: the queued job survives and the scheduler cursor remembers the
  last handled occurrence.
* **In-memory state**: tenants, projects, endpoints, signed-event snapshots
  and the delivery log are process-local. A restart keeps jobs and schedule
  cursors, not the project rows; a production app replaces these maps with
  the ORM. There is no cross-store transaction between the in-memory project
  row, the file queue and the webhook delivery log.
* **File queue and lease limits**: `FileAdapter` and `LeaderLease` are
  single-host file mechanisms. Do not open the same data directory from two
  processes; a shared broker/lease would replace both.
* **Scheduler is synchronous**: the host calls `SaasApp`'s tick route/method
  with a clock; there is no background timer thread and no bundled time-zone
  database. The app uses UTC; `iron-schedule` supports fixed offsets and
  caller-supplied DST rules.
* **Scheduled hook**: the scheduler hook is a closure around the real
  `Queue::enqueue_serialized`, the same mechanism as
  `iron_jobs::ScheduledJobHook`, extended to carry the tenant job name and log
  path. `cleanup:<tenant>` uses `RunOnce` (coalescing missed days); `audit:<tenant>`
  uses `Skip` (reporting missed hours and queueing nothing). Both choices are
  explicit and visible in the tick report.
* **Webhook worker**: no outbound HTTP client is included. Events are signed
  and queued in `InMemoryDeliveryLog`; the attempt route records receiver
  outcomes and exercises `RetryPolicy` (three attempts, 1 s base delay, 60 s
  cap, then `dead_letter`). A real deployment adds an HTTP worker that posts
  the signed body and reports the status to the same log.
* **Auth**: actor headers are a gateway seam, not authentication. The tenant
  is always resolved by `iron_tenancy`; malformed hosts, missing tenants,
  disabled tenants and invalid roles fail closed.

## Notes for maintainers

* `serde_json` bodies with unknown fields return 400.
* Delivery ids contain colons (`<len>:<event>:<endpoint>`); the attempt route
  accepts them as one path segment under `/webhooks/deliveries/{id}/attempt`.
* Replay keys are scoped per tenant and event (`acme:evt_1`), and a failed
  signature never consumes a replay key.
* External tests use `SaasApp::build(temp_dir)`; `SaasApp::build_for_server`
  reads `HOST`, `PORT` and `IRON_ENV`.
