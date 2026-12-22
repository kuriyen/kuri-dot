# kuri-dot — every account a dot, and chat the lines between them

A home's people and its agents are dots. Each dot is an account: who it is,
the devices it signs in from, and who it may reach. Chat is what connects
dots, one to one or in groups, and an agent talks there as any other dot does.

kuri-dot is part of [Kuriyen](https://github.com/kuriyen). Its traffic goes
over [Kuri Link](https://github.com/kuriyen/kuri-link).

> **Status:** the household is here, in `server/`: kept in an embedded
> SQLite file behind an interface of its own, and served as the Kuri Link
> app `dot`. Chat, and the Flutter package with its pages in `app/`, are
> not here yet.

## The household

Who lives in the home, who among them is under age and who is an owner,
their devices and the services each may use: the household is account data,
and kuri-dot is where it is kept. Every service learns it from the claims
the home's gateway puts on each request, and the gateway's copy is filled
from kuri-dot, never the other way round.

It is a numbered log of changes: a person added or removed, said to be a
minor or an owner, a pairing ticket issued or withdrawn, a device paired or
removed, a service added, removed, given to a person or taken back. Each
change is checked against the household as the log says so far, and the
rules are kuri-dot's, so the household reads the same to whoever folds it:

- A name once given to a person is never given again.
- Every change says every claim: a person is added with `minor` and
  `owner` both, never a default.
- An owner is an adult. Once there is anyone, there is an owner: the first
  person is one, and the last cannot be removed or stop being one.
- A device is paired from a ticket written first, for one person and one
  role, and the ticket pairs one device.
- Removing a person takes their devices, their tickets and what they were
  given; their name stays used.

Only the home's setup service reads and writes it: a request whose claims
are the service `setup`'s and name no person. Every device, a person's
included, is refused with `not_setup`.

| Method | Arguments | Answer |
|---|---|---|
| `household.write` | `after`, the newest number known; `change` | `number`, the change's |
| `household.read` | `after`; `limit`, at most 500 | `newest`, and the `entries` after `after` |
| `household.state` | none | `number`, and the `household` folded up to it |

A write after a number that is no longer the newest is refused with `moved`,
unless it is the very change written after that number, which answers with
the number it was given: setup retries a write it never heard back from. A
refused change takes no number. A fault's message is `<code>: <detail>`;
`server/src/fault.rs` lists the codes.

## Running it

```
kuri-dot STATE
```

STATE is a folder kuri-dot keeps everything in: the log
(`household.sqlite`), its key, and the gateway's address. It pairs with the
gateway once, from a back-end ticket left in STATE as `gateway.ticket`,
which it removes; from then on it finds the gateway by the address it kept.

STATE is open to its own user alone (0700), and set so at every start. If it
is not there it is made, and so are the folders above it that are missing,
each 0700 as well.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. Unless you explicitly state
otherwise, any contribution intentionally submitted for inclusion in this work,
as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.
