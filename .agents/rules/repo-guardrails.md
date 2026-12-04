---
description: Guardrails specific to explosive-sandbox — where hostile workloads may run.
---

## Repo guardrails

- A hostile acceptance workload (memory bomb, fork bomb) **MUST** run only on a backend whose
  `enforced` field reports `hard` for the resource it exhausts — the `apple-container` backend for both
  today.
