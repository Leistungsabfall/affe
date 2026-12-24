# Vendored syntaxes

`build.rs` starts from `two_face::syntax::extra_newlines()` (the syntax set of `bat`, `two-face`
0.5.3+bat-0.27.0), adds every `*.sublime-syntax` file in this directory and embeds the result.

## Files

| File | Origin | Licence |
|---|---|---|
| `TextWithComment.sublime-syntax` | Written for Affe (port of `149165e:src/lexers/text_with_comment_lexer.py`) | MIT (Affe) |

## Syntaxes from `bat` (Requirement 1.3)

The spec expects SSH Config, sshd_config, fstab, hosts, passwd, group, resolv, syslog, Log and systemd
to be vendored from a pinned `bat` commit. Checking the pinned commit showed that all of them except
systemd are **already part of `two-face` 0.5.3+bat-0.27.0**, so vendoring them would only add duplicate
syntaxes (same names, same extensions). They are therefore taken from `two-face`; this table records
where they come from upstream so that the provenance and licences are traceable.

Pinned `bat` commit: **`a1a7917e6bdceb8ba0563254b339935df914c9db`** (tag `v0.27.0`,
<https://github.com/sharkdp/bat>). `two-face` is pinned to the matching `=0.5.3+bat-0.27.0`.

| Syntax name in the set | Upstream path in `bat` at the pinned commit | Upstream licence notice |
|---|---|---|
| `SSH Config`, `SSHD Config` (+ hidden `SSH Common`, `SSH Crypto`, `Known Hosts`) | `assets/syntaxes/02_Extra/ssh-config` (git submodule, <https://github.com/robballou/sublimetext-sshconfig>, commit `bf49e9181c6bf992a86beb133144d2651e826ddc`) | see that repository |
| `fstab` | `assets/syntaxes/02_Extra/Fstab.sublime-syntax` | as distributed by `bat` (MIT OR Apache-2.0); no per-file notice in the file |
| `Hosts File` | `assets/syntaxes/02_Extra/hosts` (git submodule, <https://github.com/tijn/hosts.tmLanguage>, commit `60ed92c472dc6038a13a38d033bba6bc64fd6913`) | see that repository |
| `passwd` | `assets/syntaxes/02_Extra/Passwd.sublime-syntax` | as distributed by `bat` (MIT OR Apache-2.0); no per-file notice in the file |
| `group` | `assets/syntaxes/02_Extra/Group.sublime-syntax` | as distributed by `bat` (MIT OR Apache-2.0); no per-file notice in the file |
| `resolv` | `assets/syntaxes/02_Extra/Resolv.sublime-syntax` | as distributed by `bat` (MIT OR Apache-2.0); no per-file notice in the file |
| `syslog` | `assets/syntaxes/02_Extra/syslog.sublime-syntax` | as distributed by `bat` (MIT OR Apache-2.0); no per-file notice in the file |
| `log` | `assets/syntaxes/02_Extra/log.sublime-syntax` | as distributed by `bat` (MIT OR Apache-2.0); no per-file notice in the file |

`two-face` ships `bat`'s full acknowledgements (the per-syntax upstream licences) in its crate
(`generated/acknowledgements_full.bin`); `bat`'s own licences are `LICENSE-MIT` and `LICENSE-APACHE` in
the `bat` repository, and `two-face` is `MIT OR Apache-2.0`. The per-file upstream licences were not audited individually; they are exactly those listed in `bat`'s acknowledgements. Because no file of `bat` is copied into
this repository, there is no licence text to copy next to a vendored file.

### systemd

`bat` has **no systemd syntax** (neither at the pinned commit nor at current master, checked with
`git grep` over `assets/` and `.gitmodules`), so none can be vendored from it. Nothing was invented:
`src/highlight/mapping.rs` maps the systemd unit extensions (`.service`, `.target`, …) to the closest
existing `bat` syntax, `INI`.
