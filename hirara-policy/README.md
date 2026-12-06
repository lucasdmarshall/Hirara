# hirara-policy

The Rust policy engine behind the Hirara hub: risk tiers, bound one-time human
approvals, session taint, secret DLP and a hash-chained audit log. The hub loads
it as the `hirara_policy` Python extension. See [../SAFETY.md](../SAFETY.md).

```sh
cargo test
maturin develop --release        # into the active virtualenv
```
