# Testing a web app

Two ways in. A **check file** is a test you keep in your app's repository and run again after each
change. The **worker** is what an agent drives one step at a time while it looks for a fault.

## Check files

```sh
ekyuma check flows/add-todo.json
```

```json
{
  "name": "add a todo",
  "base": "http://localhost:3000",
  "steps": [
    {"open": "/"},
    {"fill": {"role": "textbox", "name": "New todo"}, "text": "milk"},
    {"click": {"role": "button", "name": "Add"}},
    {"expect_text": "1 left"},
    {"expect_no_problems": true}
  ]
}
```

Exit code 0 means every check passed, 1 that one did not, 2 that a check could not be run.

A failed check says which step, why, what on the page came nearest, the page as it was, and every error
and broken request with the step it happened in. `--json` gives the same as data.
`--screenshots DIR` adds a picture of the page where a check failed. `--max-memory-mb` and
`--max-cpu-secs` hold a run to a limit, as they do the worker.

### Naming things

Name things as a snapshot does: `{"role": "button", "name": "Add"}`. The roles are those a snapshot
shows (`button`, `link`, `textbox`, `checkbox`, `radio`, `combobox`, `heading`, `listitem` and so on).
There are no CSS selectors: what a check can find, a person can find.

| Key | Meaning |
|---|---|
| `role` | what kind of thing |
| `name` | its whole name |
| `name_has` | a part of its name |
| `nth` | which one, from 1, when several match |
| `within` | look only inside this, itself named the same way |

A step that acts needs exactly one match. A step that expects something of the page waits up to
`timeout_ms` (5,000) for it, and gives up sooner when the page has nothing left to do. Set `timeout_ms`
for the file or for one step. `expect_no_problems` and `expect_accessible` do not wait: they judge what
there is at that moment.

`expect_text` reads the page as it is written, so words split over several elements still match. It also
reads an image's `alt`, an `aria-label`, a button's value and the hint in an empty field.

### Steps

| Step | With |
|---|---|
| `{"open": "/path"}` | `status`, when the page should answer something else than a success |
| `{"click": thing}` | |
| `{"fill": thing}` | `text` |
| `{"select": thing}` | `option` |
| `{"set": thing}` | `checked`: true or false |
| `{"press": thing}` | `key` |
| `{"submit": thing}` | |
| `{"back": true}` | |
| `{"sign_in": "name"}` | `url`, the sign-in page |
| `{"fill_secret": thing}` | `login`, and `secret`: `user` or `pass` |
| `{"network": "offline"}` | `online`, `3g`, `2g`, `flaky` or `offline` |
| `{"expect": thing}` | `value`, `checked`, `disabled`, `count` |
| `{"expect_gone": thing}` | |
| `{"expect_text": "words"}` | |
| `{"expect_no_text": "words"}` | |
| `{"expect_url": "/path"}` | a part of the address |
| `{"expect_no_problems": true}` | `ignore`: a list of parts of errors or addresses to let pass |
| `{"expect_accessible": true}` | `ignore`: a list of rule names, or parts of the elements, to let pass |

### Accessibility

`expect_accessible` judges the page as it is at that moment, so put it after a step that waits for the
page. It looks only at what is in view, and finds:

| Rule | The fault |
|---|---|
| `no-name` | a button, link or field with nothing to say what it is |
| `img-alt` | an image with no `alt` |
| `not-a-control` | an element with `onclick` that a keyboard cannot reach |
| `broken-reference` | a label or `aria-labelledby` that names an id the page does not have |
| `duplicate-id` | two elements with the id a label or aria attribute names |
| `page-title`, `page-lang` | no title, or no `lang` on `<html>` |

It is a short list of faults that are seldom wrong. It does not judge contrast, focus order or the
size of targets, and a listener added by a script is not seen.

### The rest of the file

| Key | Meaning |
|---|---|
| `allow` | other origins the app may call, such as `https://api.example.com` |
| `allow_private` | the same, for one on this machine or your network |
| `network` | the connection the run starts on |
| `scripts` | page scripts, on unless `false` |
| `max_requests` | 1,000 unless set |

A run reaches the origin of `base` and what the file lists, and nothing else. A refused request shows in
the report, so add what the app needs.

### Signing in

A check names a login and never holds one. The person who runs it sets it up:

```sh
export EKYUMA_LOGIN_TEST_ORIGINS=http://localhost:3000
export EKYUMA_LOGIN_TEST_USER=someone@example.com
export EKYUMA_LOGIN_TEST_PASS=...
```

```json
{"sign_in": "test", "url": "/login"}
```

The password is typed only on the origins the variable lists, so a check file cannot send it anywhere
else, and it is blanked from every report.

Use a test account, and read a check file before you run it with a login set. A file that types guesses
into the app can learn from what comes back blanked
[whether one of them was the password](techdebt/checks-can-guess.md).

### Several people at once

A chat, a buyer and a seller, an admin and a member, two people editing one thing: list who takes
part in `people`, and say on each step whose it is with `as`.

```json
{
  "name": "order and accept",
  "base": "http://localhost:3000",
  "people": ["buyer", "seller"],
  "steps": [
    {"as": "buyer", "sign_in": "buyer", "url": "/login"},
    {"as": "seller", "sign_in": "seller", "url": "/login"},
    {"as": "seller", "open": "/orders"},
    {"as": "buyer", "open": "/order"},
    {"as": "buyer", "fill": {"role": "textbox", "name": "Item"}, "text": "seed {run}"},
    {"as": "buyer", "click": {"role": "button", "name": "Order"}},
    {"as": "seller", "expect_text": "seed {run}"},
    {"as": "seller", "click": {"role": "button", "name": "Accept"}},
    {"as": "buyer", "expect_text": "Accepted", "reloading": true}
  ]
}
```

Each person has a browser of their own: their own cookies, storage, page and connection. A browser
stays open while the others act, so a request its page sends a moment later still goes out, and
what arrives for it is there when its turn comes. Steps run one at a time, in the order written.
A name is up to 32 letters, digits, `-` and `_`, and there are at most 8 people.

**Waiting for another person.** An `expect` step waits up to `timeout_ms`, so it is how one person
waits for what another did:

- A page that updates itself (a socket, or asking the server again) needs nothing more. If it has
  nothing left that could change it, the step fails at once and does not sit out the time.
- A page that changes only when it is loaded again needs `"reloading": true`. The runner then loads
  the address again about once a second until the step holds or its time is up. Typed words that
  were not sent are lost, as with a reload button. Only what a loaded-again page shows is judged,
  and a reload that answers 400 or above, or sends an `expect_gone` elsewhere (to a sign-in page,
  say), proves nothing.
- When a step without it fails and a reload would have shown the thing, the report says so: the
  change was saved but never reached the page.

**Showing that something never arrives.** A step that expects something gone or absent holds the
moment it is true, which on a page that updates itself may be before anything could have arrived.
Wait first for something sent after it, then expect the absence.

`{run}` in a step stands for a name that is new on every run. Put it in what one person writes and
another looks for, or a pass can come from what the last run left in the app. `--run-id NAME` sets
it, and is required with `--record` or `--replay`.

`expect_no_problems` and `expect_accessible` judge everyone when they have no `as`.
`{"as": "seller", "network": "offline"}` cuts one person off and leaves the others online.

A failed report says whose step failed and where the others were, and `--screenshots` adds a picture
of each person's page. Every login the file names is blanked from all of it.
[Limits](techdebt/checks-with-people.md).

### Without the app

`--record FILE` keeps what a run was answered and `--replay FILE` runs the same check with no network.
[Recording limits](techdebt/replay-limits.md) says what the file holds. It is private.

## Looking for a fault with the worker

To explore as several people, start one worker for each. Each has its own cookies and page, and the
`wait` op lets one hear what another did.

The op `problems` lists what has gone wrong: console errors and warnings, uncaught errors with the file
that threw, what the engine does not support, and every request that answered 400 or above, got no
answer or was refused. It takes `since`, the number an earlier `log` or `problems` gave as `next`.

```json
{"id": 7, "op": "problems"}
```

Something listed as `unsupported` is a gap in Ekyuma and may not be a fault in your app. Check it in
another browser.

The op `audit` lists the accessibility faults of the page as it is, the same ones `expect_accessible`
finds.

```json
{"id": 8, "op": "audit"}
```

## What it cannot tell you

Ekyuma is not Chrome or Safari. A pass here says the flow works in this engine, not that it looks right
or behaves the same in the browsers your users have.
