# jj-upload

`jj upload` pushes each change of a stack as its own branch and opens one stacked merge/pull request per change (GitLab, GitHub). It drives the forge through `forge`, a small client over `glab`/`gh` (`pkgs/forge`).

## Install without Nix

Both tools build with plain cargo. You need:

- Rust (stable, via [rustup](https://rustup.rs)).
- `jj` on PATH.
- `glab` (GitLab) or `gh` (GitHub) on PATH and logged in (`glab auth login`, `gh auth login`).

Install both binaries into `~/.cargo/bin`:

```sh
cargo install --locked --git https://github.com/NikodemMarek/infra jj-upload forge
```

Add the commands to `~/.config/jj/config.toml`:

```toml
[aliases]
upload = ["util", "exec", "--", "jj-upload"]
sync = ["util", "exec", "--", "jj-upload", "sync"]
stack = ["util", "exec", "--", "jj-upload", "stack"]

[upload]
bookmark-prefix = "<initials>/"
```

`bookmark-prefix` is optional (default: the part of your jj `user.email` before `@`, then `/`). Run `jj upload --help` for the options. Re-run the `cargo install` command with `--force` to update.
