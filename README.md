<div align="center">

  <h1 align="center">Halcyon CLI</h1>

[Website](https://halcyon.omni.dev) | [Discord](https://discord.gg/omnidotdev) | [X](https://x.com/omnidotdev) | [Threads](https://www.threads.com/@omnidotdev)

</div>

**Halcyon CLI** checks a site or a preview deployment with [Halcyon](https://halcyon.omni.dev) from a terminal or any CI system, and exits non-zero when the audit finds new serious issues. On GitHub, the [Halcyon Action](https://github.com/omnidotdev/halcyon-action) does the same as a workflow step.

## Installation

| Platform | Channel | Command / Link |
| --- | --- | --- |
| All | [GitHub Releases](https://github.com/omnidotdev/halcyon-cli/releases) | Download from the releases page |
| macOS / Linux | [Homebrew](https://github.com/omnidotdev/homebrew-tap/blob/master/Formula/halcyon-cli.rb) | `brew install omnidotdev/tap/halcyon-cli` |
| Arch Linux | [AUR](https://aur.archlinux.org/packages/omnidotdev-halcyon-cli) / [AUR (bin)](https://aur.archlinux.org/packages/omnidotdev-halcyon-cli-bin) | `paru -S omnidotdev-halcyon-cli` or `paru -S omnidotdev-halcyon-cli-bin` |
| Any | Source | `cargo build --release` (binary at `target/release/halcyon`) |

With the [Omni CLI](https://github.com/omnidotdev/cli), `omni plugin install halcyon` installs it, and `omni halcyon check ...` runs it.

## Before you start

Create a workspace API key in Halcyon: open your workspace, then **API keys**. Owners and admins manage keys. Workspace API keys come with Pro (up to 3 keys) and Team or Enterprise (unlimited); the Free plan has none.

The CLI reads the key only from the `HALCYON_API_KEY` environment variable, never from an argument, so it stays out of shell history. In CI, set it from a secret.

## Usage

```sh
export HALCYON_API_KEY=hcy_...

# audit a URL
halcyon check https://example.com

# audit a preview deployment, compared with the saved site's latest audit
halcyon check https://pr-42.preview.example.com --site marketing-site

# fail on any serious finding, crawl up to 25 pages, print JSON
halcyon check https://example.com --fail-on any-serious --max-pages 25 --json
```

| Option | Default | Description |
| --- | --- | --- |
| `<url>` | The site's URL | URL to audit. Optional with `--site` |
| `--site <slug>` | | Slug of a saved Halcyon site. Compares the audit with the site's latest audit, and lets the URL be any public host, such as a preview domain |
| `--fail-on <policy>` | `new-serious` | `new-serious` fails on critical or serious findings the baseline did not have; `any-serious` fails on any critical or serious finding; `never` only reports |
| `--max-pages <n>` | `10` | Most pages to crawl, capped by your plan |
| `--timeout-minutes <n>` | `20` | Minutes to wait for the verdict |
| `--json` | | Print the result as JSON on stdout (`auditId`, `verdict`, `exitCode`, `message`, `score`, `newSerious`, `reportUrl`, and the full status under `audit`) |
| `--api-url <url>` | `https://api.halcyon.omni.dev` | Halcyon API URL (also `HALCYON_API_URL`) |

Without `--site`, the audit compares with nothing, so every serious finding counts. Ignored findings never fail a check. Each check counts toward your workspace's monthly audits.

### Exit codes

| Code | Verdict | When |
| --- | --- | --- |
| 0 | `pass` | No blocking findings, or `--fail-on never` |
| 1 | `fail` | Blocking findings, listed in the output |
| 2 | `error` | The audit could not run, the audited URL failed to load, answered an error or redirected to another site (such as a sign-in page), most pages failed, the key was refused or missing, or the verdict did not arrive within `--timeout-minutes` |

### How it waits

- If Halcyon is starting up (HTTP 502, 503 or 504, or no connection), the CLI retries for up to two minutes
- If the workspace already has two CI audits queued or running, it waits for the time Halcyon asks for, then starts the audit
- It checks the audit every 10 seconds, backing off to every 30

Progress goes to stderr; the result goes to stdout.

### Shell completions

```sh
# zsh (a directory on your $fpath)
halcyon completions zsh > ~/.zfunc/_halcyon
# bash
halcyon completions bash | sudo tee /etc/bash_completion.d/halcyon
# fish
halcyon completions fish > ~/.config/fish/completions/halcyon.fish
```

## Development

```sh
bun install    # changesets and git hooks
cargo test
cargo clippy --all-targets -- -D warnings
```

The crate version is driven by `package.json` (Changesets); `scripts/syncVersion.ts` propagates it to `Cargo.toml`, so change the version through a changeset rather than by hand. Merging the "version packages" pull request builds the binaries, creates the GitHub Release, and updates the Homebrew tap and the AUR packages.

## License

The code in this repository is licensed under Apache 2.0, &copy; [Omni LLC](https://omni.dev). See [LICENSE.md](LICENSE.md) for more information.
