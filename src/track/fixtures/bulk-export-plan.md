---
description: how reports leave the app
---

# Bulk export

## Goal

Anyone can export a report of any size,
with no timeout.

## Prerequisites

- A bucket exists already.
- [ ] Bigger disk for the workers.

## Steps

Each step is one MR.

- [x] **A. Export job.** A table and a worker that own one export.
- [ ] **B. `feat(export): stream the rows`.** Read 1,000 rows at a time (D1).
  Needs A.
  - [ ] B1 the reader. Needs Z.
  - Done when: a million rows export in
    a constant memory.

  ```sh
  # Needs C.
  export --all
  ```
- [ ] **C. Progress bar**, saved once a second. Depends on A (the table). See [!77](https://gitlab.com/acme/widgets/-/merge_requests/77).
- [ ] **D. Download link.** Signed (D2). Needs B and C.
- [ ] **E. Bigger cluster.** Blocked by the quota request.
- [ ] **F. Mail when it is ready.** Needs D, Q7.

## Follow-ups

- [ ] Drop the old export. Needs D.
- [x] **X. Tell support.**

## Decisions

- **D1. CSV only.** Excel opens it.
- **No id.** A step cannot name it.

| # | Decision | Why |
| --- | --- | --- |
| D2 | Links die after 7 days | A mail leaks |

## Out of scope

- Zip files.
- Exports by
  phone.
