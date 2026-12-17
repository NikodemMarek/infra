# jj-upload

`jj upload` pushes each change of a stack as its own branch and opens one stacked merge/pull request per change (GitLab, GitHub). It drives the forge through `forge`, a small client over `glab`/`gh` (`pkgs/forge`).

## Descriptions

The MR title and description are synced both ways. The MR text counts as edited on the forge when it differs from every description the change has had locally (read from the change's evolog).

- MR text edited on the forge: `jj upload` and `jj sync` pull it into the commit description.
- MR text equal to an earlier local description (only the commit was edited): `jj upload` sends the commit description to the MR, before pushing.
- Both edited: the forge wins and the local edit is overwritten.
- `jj sync` only pulls, it never writes to the forge.

Timestamps are not used to decide: GitLab's REST API has no edit time and `updated_at` moves on any activity, GitHub needs GraphQL for it, and jj commit timestamps move on every rebase.

### Quick actions

Put `/label ~name` on a body line of the commit description. GitLab applies it when the MR is created or the description is sent, and removes the line from the MR text; `jj upload` takes the cleaned text into the commit in the same run, both on creation and when the description is sent. This way SoftNet MRs get `skip_changelog_generation` at creation and the changelog bot never commits. GitHub has no quick actions: the line stays as text (labels there need `gh`).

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
