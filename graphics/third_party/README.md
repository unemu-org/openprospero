# third_party

`unemups4` here is a **symlink, not a copy** (created by `tools/link-unemups4.sh`, gitignored).
The GPU runtime prototype (`tools/replay`) depends on unemups4's GPU crates by path through it:
`ps4-core`, `ps4-gnm`, `ps4-gcn`, `ps4-gpu`. Those crates are GPL-3.0-only today; the owner will
relicense the parts OpenProspero takes to BSD (ADR-007, ADR-008). Until then no unemups4 code is
copied into this repository, and anything built against it is GPL-3.0 as a combined work.
