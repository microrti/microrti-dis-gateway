# Guidance for coding agents

This repository is developed with the help of AI coding agents, under human direction and review. This
file tells an agent what it needs before changing anything.

## What this is

`microrti-dis-gateway` is a federate between a DIS network (IEEE 1278.1) and an HLA 4 federation execution
on the RPR FOM 2.0, built on the published crates of [MicroRTI](https://github.com/microrti/microrti)
(`microrti-client`, `microrti-encoding`). Its README explains what crosses the gateway, how the modules fit
and the limits; read it first.

| Module | Role |
| --- | --- |
| `dis` | the DIS codec of the translated PDUs, datagram cutting, the layer for older simulators |
| `rpr` | names, datatypes and views of the RPR FOM 2.0; no dependency on DIS |
| `geo` | WGS 84, Euler angles and local attitudes, dead reckoning |
| `bridge` | the core: deterministic, without I/O (ownership, anti-echo, timeouts, heartbeats) |
| `hla` | the federate on `microrti-client` |

## Commands

```sh
cargo fmt --all
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features --no-fail-fast
cargo test --test integration <file>::   # the tests of one file while iterating
```

The files of `tests/` are modules of one executable, `tests/main.rs`: a new file is declared there (a test
fails otherwise). A file that must stay out of that executable gets its own `[[test]]` in `Cargo.toml` and a
place in the `OWN_EXECUTABLE` list of `tests/main.rs`. All three gates must pass before a change is
proposed. Report the real `test result:` totals; never state that a test passes without having run it.

## Rules that are easy to break

* **The standards are the reference, and their prose is licensed.** Cite clause numbers of IEEE 1278.1,
  IEEE 1516 or the SISO products; never paste their text into code, comments, docs or tests. When a
  standard is silent or contradicts itself, say so in the change instead of settling it silently.
* **No SISO files in the repository.** The RPR FOM 2.0 modules are given to the gateway at run time; the
  tests use a generated module with the same names. See `NOTICE`.
* **No panic on outside input.** No `unwrap`, `expect` or `panic!` on anything that comes from the DIS
  network or from the federation. No `unsafe`.
* **The core stays without I/O.** `bridge` gets time and events from its caller; no sockets, clocks or files
  there, and no `HashMap` iteration order visible outside.
* **Tests prove behaviour.** Drive real behaviour through public APIs; a test must fail when the code is
  wrong. Never weaken or delete an existing test to get a green run. No fixed ports (bind port 0), no sleeps
  a loaded machine can stretch past a deadline. Positions in tests are synthetic points over open ocean.
* **A change MicroRTI must make goes to MicroRTI first.** This crate uses the published API of
  `microrti-client`; it does not patch or vendor it.
