# Limits of checks with several people

- `--record` and `--replay` are refused. A recording holds the answers of one browser in the order
  it asked. With several, a page left open asks when real time says, so a replay could not keep the
  order.
- Steps are taken one at a time. Two people cannot be made to press at the same instant, so a fault
  that needs two requests in flight together is not found this way.
- A value cannot be carried from one person's page into another's step, such as an invite link that
  only the first page shows.
- All the browsers are in one process. `--max-memory-mb` and `--max-cpu-secs` hold them together,
  and an engine fault in one ends that check.
- A step with `reloading` sends the same requests again until it holds, so it counts against
  `max_requests`.
