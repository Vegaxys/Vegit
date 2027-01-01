# Vegit

A fast, friendly desktop Git client written in Rust with [egui](https://github.com/emilk/egui) (eframe).
No AI features, no account, no subscription: it drives your own `git` install, so credentials,
hooks, config and SSH keys behave exactly as they do in a terminal.

[![Vegit – A Fast, Friendly Desktop Git Client](https://img.youtube.com/vi/QB5GjLwnyeY/maxresdefault.jpg)](https://youtu.be/QB5GjLwnyeY)

## Features

- **Commit graph**: branches, tags, remotes, merges and stashes laid out in stable lanes, with commit search.
  Columns can be resized, shown or hidden from the gear at the end of the header (with a compact layout and
  a reset), the current branch is pinned to the left, and clicking "Author" filters commits by author.
  Dates read `dd-MM-yyyy HH:mm`. A branch label too long for its column is cut with "…", and labels that
  do not fit fold into a "+N" badge whose list opens on hover. Hold the middle mouse button and drag to pan
  the history. Loads the last 3,000 commits so refreshes stay quick.
- **Right-click menu** on any commit: push, pull, bring a branch into the current one or replay the current
  one on top of it, start a pull request, rename or delete a branch, and copy the SHA, commit link, branch
  link or branch name. Double-click a branch label to check it out.
- **Merge options**, in the branch menus: « Bring feature into main » (merge), « … as one commit » (squash:
  the changes are staged and the commit message is prefilled with the list of combined commits),
  « Replay main on top of feature » (rebase), and under « More options » « Always create a merge commit »
  (`--no-ff`) and « Only if no merge commit is needed » (`--ff-only`). The git command is in each tooltip.
- **Staging**: stage, unstage or discard files one by one, in bulk or by folder, and stage or unstage
  single hunks. File lists switch between full paths and a folder tree ("Path" / "Tree"), sorted by name
  or by kind of change.
- **Diffs**: hunk, inline or split view, virtualized so huge diffs (Unity scenes, big asset imports) stay smooth.
  Image changes (PNG, JPEG, GIF, WebP, BMP, ICO, TGA, SVG) can be rendered side by side.
- **Commit**: summary and description, amend the previous commit, undo / redo the last commit.
- **Branches and remotes**: create, check out (local or remote), fetch, pull, push (with force), stash and pop.
- **Remotes**: the "+" of the remotes header opens « Add remote »: paste an address, Vegit checks it answers
  (`ls-remote`, errors explained in plain words) and proposes a name (`origin`, or `upstream` for the original
  of a fork). Right-click a remote's name to fetch it alone, rename it, change or copy its URL, open it on
  GitHub/GitLab/…, or remove it (nothing is deleted on the server).
- **Push…** (right-click Push): choose the remote and the branch name on the server, and also push the new
  tags on the pushed commits (one by one, lightweight tags included). The toolbar Push stays one click and
  only asks where to push for a first push when there are several remotes.
- **Tags on the server**: after each fetch or push Vegit asks the server which tags it has; the others get a
  « local » badge. Right-click a tag to push it; creating a tag offers « Push it to origin » in the toast;
  deleting a tag can also delete it on the server.
- **Upstream**: right-click a local branch to « Track a remote branch… » or « Stop tracking ». A branch whose
  remote branch was deleted shows « gone » and offers « Delete local branch too ».
- **Deleting a branch** happens at once with an Undo in the toast. If the branch has commits that no other
  branch has, they are listed first and « Delete anyway » is needed.
- **Undo for every local action**: commits, merges, rebases, resets (hard ones too), branch and tag
  changes, stashes and discards are recorded; the toolbar says what it takes back (« Undo rebase »,
  « Undo discard (3 files) »), each toast has its Undo, and Ctrl+Z / Ctrl+Y work. Files a discard or a hard
  reset would lose are saved first in `refs/vegit/backups/` (kept 30 days). Once a branch is pushed, its
  Undo is greyed: undoing would need a force push. Discards, hard resets and stash deletes no longer ask
  for confirmation.
- **Activity** (sidebar): the recent history of the repository (reflog) in plain sentences; click a line
  to show it, right-click to restore it as a new branch.
- **Drag and drop**: drag a branch (graph label or sidebar) onto a local branch for « Bring … into … »,
  « … as one commit », « Replay … on top of … » or the « More options ».
- **Picking several commits**: Ctrl+click and Shift+click in the graph; the detail panel lists them.
- **Editing history** (right-click a commit of the current branch): « Edit message… », « Combine with the
  commit below » (keep both messages, keep the one below, or write a new one), « Remove this commit »,
  « Move up » / « Move down », each in one click with Undo. « Edit history from here… » turns the detail
  panel into the list of commits: drag to reorder, pick what happens to each, then « Apply N changes ». It
  warns when commits are already on the server and refuses ranges with merge commits. No editor ever opens:
  git receives the prepared list from Vegit itself (`vegit --sequence-editor`).
- **Add to an earlier commit…** (commit panel): the staged changes go into a commit not pushed yet
  (`commit --fixup` + `rebase --autosquash`).
- **Conflicts block by block**: a conflicted file opens as cards, both versions side by side and titled with
  the branch names (even during a rebase, where git swaps "ours" and "theirs"), the original underneath
  (« Show the original », zdiff3 style), and « Keep main », « Keep feature », « Keep both » (in either
  order), « Edit… ». Lines can also be picked one by one, in the order wanted (« Use the 3 picked
  lines »); lines found on one side only are tinted. Each card sits between numbered lines of the file
  (« Whole file » shows all of it), and « Keep a whole side » settles every conflict at once.
  « 2 of 5 conflicts left »; the last choice marks the file resolved and opens the next conflicted file.
  A file deleted on one side offers « Keep the file » or « Delete it »; a binary file, one whole version.
  Every choice has its Undo. « Open in my merge tool » too.
- **Worktrees**: « Open in a separate folder… » on a branch (or « Work on it in a separate folder » when
  creating one) makes a folder and a tab; a « Worktrees » section lists them with a dot when they have
  changes; branch labels open elsewhere carry a folder badge and double-click goes to that tab; switching to
  such a branch offers « Go there »; « Remove folder… » offers to stash the changes first; vanished folders
  are pruned on refresh.
- **Git LFS** (for Unity projects): a banner when the project uses LFS but LFS is missing; « LFS 12.4 MB »
  badges in the file lists; previews show the real picture behind a pointer; staging a file over 50 MB
  suggests storing its kind with LFS; « Set up LFS for Unity… » (editable patterns, scenes and prefabs
  lockable); « Lock so others don't edit it » / « Unlock » on files; a « Big files (LFS) » section lists
  my locks and others' (refreshed after each fetch), with « Force unlock » under More options; files locked
  by someone else show « Locked by Alice since Tuesday »; after a push, a file I still lock offers « Unlock it ».
- **Staging lines**: click changed lines in a diff's gutter, then « Stage 3 lines », « Unstage » or
  « Discard » (with Undo).
- **Comparing**: Ctrl+click two commits for « Comparing a1b2c3 → d4e5f6 · 12 files »; right-click a branch
  → « Compare with main »: commits only on each side, and « What feature changed » since they split.
- **Searching**: the search field has modes: Message, Author, Changed text (`log -S`, every branch, in the
  background) and File path; right-click a commit → « Search files at this commit… » (`git grep`).
- **Full history**: scrolling to the bottom loads the next 3 000 commits; a commit not loaded yet (a link,
  Activity, a search) is loaded on demand.
- **Stash**: « Stash these files » on picked files, « Turn into a branch… » on a stash, « Delete all » on
  the Stashes header (with Undo).
- **Copying several commits**: right-click picked commits → « Copy 3 commits onto main » (oldest first);
  More options: « Mention the original commit » (`-x`), « Apply the changes without committing ».
- **Finding the commit that broke something** (`bisect`): right-click a commit that worked; a banner asks
  « Does the problem happen here? » (Yes, broken / No, it works / Can't test / Stop), the graph greys the
  commits already ruled out, and the first broken commit is named and selected. More options: run a test
  command automatically.
- **Move only my commits onto…** (`rebase --onto`), on a local branch, says how many commits will move.
- **Submodules**: « + » to add one, « Update to latest », « Sync URL », « Remove » (the three git steps in one),
  and a « new commits » badge when one moved.
- **Your GitHub repositories** on the welcome page: every repository your account can reach, searchable, last
  pushed first. Click one to fill in the clone address. Uses the sign-in git already has.
- **Clone options**: branch (listed from the server), « Only recent history (faster) », « Include
  submodules »; « Load full history » later from the repository menu.
- **Cleanup** (right-click the trash button): « Delete all new files (12) » with Undo; « Also remove ignored
  files… » with the space freed and a warning when Unity's Library/ is included.
- **Repository menu** (click its name): « Choose folders to download… » (sparse-checkout), « Speed up this
  repository » (size before / after), « Keep it fast automatically », « Check for problems ».
- **Patches**: « Save as patch file… » on one or several commits; drop a `.patch` on the window to preview and
  apply it.
- **Signatures**: signed commits carry a dot after their SHA (green when verified); the tooltip names the
  signer.
- **Commit options** (« More options » under the message, remembered per repository): sign-off, sign (when a
  key is set), skip hooks (with a warning), co-authors picked among the repository's authors.
- **Identity**: when git doesn't know your name or e-mail, the commit panel asks « Who are you? » (for all
  projects or only this one). Settings → Identity shows both levels and which one applies.
- **File history and blame** for any file.
- **Merge conflicts**: while a merge, rebase, cherry-pick or revert is in progress, a banner counts the
  conflicted files and offers Continue (once none is left) and Abort, plus « Skip this commit » during a
  rebase, cherry-pick or revert. Right-click a conflicted file to keep
  your version ("ours"), keep theirs, or mark it as resolved.
- **Pull requests** on GitHub, GitLab (including self-hosted), Bitbucket Cloud and Azure DevOps:
  list, check out and create them (drafts too). Branches with a pull request carry its icon in the graph,
  and the toolbar shows « #42 » for the current branch's one.
- **Pull request view** (GitHub; click a pull request): the pull request takes the centre (title and
  description editable in place, checks and conflicts at a glance, merge with a choice of method, comments
  and a box to add one, tabs for commits, checks and files) and its people the right (reviewers, assignees,
  labels, milestone, commit co-authors, participants, draft / ready, close).
- **Private repositories**: sign in with a token saved through git's credential helper
  (Git Credential Manager on Windows), or generate an SSH key. The app never stores secrets itself.
- **Tabs** for several repositories, clone / init / open, submodules, "open in terminal / file explorer".
  The "+" tab opens the welcome page: open, clone or create a repository, set up access to private
  repositories, try the sample, or reopen a recent one.
- **Sidebar**: branches grouped into folders (`feature/…`), with merge and rebase actions.
- **Appearance**: the interface follows the Vemark design system (title bar with tabs, a ribbon of labelled
  tool groups, flush panels split by hairlines, Inter as the interface font). Its Light and Dark themes are
  the base ones, and System (the default) switches between them with the Windows light or dark mode.
  Extra presets (Midnight, Dracula, Monokai, Nord, Dusk, Paper and Solarized light) keep their colours and
  fonts on the same layout. Settings also cover the
  interface color, UI and code fonts (including a custom font file), text size, and branch colors
  (theme, gradient, rainbow, random, a single color or the interface color).
- **Updates**: Settings → About shows the version and « Check for updates », which asks GitHub for the latest
  release and links to it. Vegit never checks on its own.
- **Author pictures** from GitHub (for `users.noreply.github.com` addresses) or Gravatar, with initials as
  a fallback. This sends a hash of each author e-mail to those services, so it can be turned off in the settings.
- **Never frozen, never half-done**: git runs on a worker thread and network operations on their own
  threads, so the window keeps drawing. While a change runs (a commit, a pull, a clone, opening a
  repository), the window under the title bar fades into a blur and ignores input, with the operation's
  name and, for clones, fetches, pulls and pushes, a bar following git's progress. A long one can be
  left running in the background ("Keep working meanwhile").

A read-only sample project is built in, so the first screen shows a realistic graph before you open anything.

## Download

Each [release](https://github.com/Vegaxys/Vegit/releases) has a Windows installer
(`Vegit-Setup-<version>.exe`: no admin rights needed, Start menu entry, uninstall from Windows Settings)
and the standalone executable. Both only need [Git](https://git-scm.com/) on your `PATH`.

To build the installer yourself, install [Inno Setup 6](https://jrsoftware.org/isinfo.php)
(`winget install JRSoftware.InnoSetup`) and run `installer\build.ps1`: it makes a release build and writes
`target\installer\Vegit-Setup-<version>.exe`, with the version taken from `Cargo.toml`.

## Requirements (building from source)

- [Git](https://git-scm.com/) on your `PATH`.
- [Rust](https://rustup.rs/) 1.85 or newer (the crate uses the 2024 edition).

Developed and tested on Windows; eframe also targets macOS and Linux.

## Build and run

```bash
cargo run --release
```

Open a repository directly:

```bash
cargo run --release -- path/to/repository
```

On macOS, build a `Vegit.app` (icon, Dock, Launchpad) and copy it to `/Applications`:

```bash
sh installer/build-macos.sh --install
```

Save a screenshot of the sample project and exit (handy for checking the UI in CI):

```bash
cargo run --release -- --screenshot out.png
```

In screenshot mode, environment variables open other screens of the sample project:

| Variable | Shows |
| --- | --- |
| `VEGIT_THEME=Dracula` | A theme preset (`System`, `Light`, `Dark`, `Midnight`, `Dracula`, `Monokai`, `Nord`, `Dusk`, `Paper`, `SolarizedLight`) |
| `VEGIT_PREVIEW_HOME=1` | The welcome page |
| `VEGIT_PREVIEW_TABS=12` | That many tabs, to see them narrow in the title bar |
| `VEGIT_PREVIEW_LOADING=0.45` | The loading overlay with its bar at 45 % (any non-number: no bar) |
| `VEGIT_TREE=1` | File lists as a folder tree |
| `VEGIT_PREVIEW_DIFF=panel.rs`, `VEGIT_DIFF_MODE=split` | The diff of an unstaged file, in `hunk`, `inline` or `split` mode |
| `VEGIT_PREVIEW_COMMIT=1`, `VEGIT_PREVIEW_HISTORY=1` | A commit's details, a file's history |
| `VEGIT_PREVIEW_PR=1` | The Create Pull Request dialog |
| `VEGIT_PREVIEW_CONFLICT=1` | A merge stopped on a conflicted file |
| `VEGIT_PREVIEW_SETTINGS=1` (or `graph`, `identity`, `about`, `update`), `VEGIT_PREVIEW_ACCESS=1` | The settings, on one of its pages, or the access dialog |
| `VEGIT_PREVIEW_QUICK=remote` | `remote`, `push`, `unmerged`: Add remote, Push…, delete an unmerged branch; `identity`: « Who are you? »; `rebase`: the banner with « Skip this commit »; `toast`: a toast with Undo; `undo`: named Undo / Redo; `picked`: three picked commits; `drop`: the menu after a drag and drop; `history`: Edit history; `conflict`: conflict cards; `worktree`: Open in a separate folder; `lfs`: Set up LFS for Unity; `compare`: two branches compared; `bisect`: the bisect banner; `options`: commit options; `prview`: the pull request view |
| `VEGIT_PR_PAGE=3`, `VEGIT_PR_UNIFIED=1`, `VEGIT_PR_COMPOSER=1`, `VEGIT_PR_REVIEW=1` | With `prview`: open a page (3: Files changed, the code review), in one column, with a line comment being written and one pending, and the « Finish your review » box |

For example (in a POSIX shell):

```bash
VEGIT_PREVIEW_HOME=1 VEGIT_THEME=Nord cargo run --release -- --screenshot home.png
```

Keyboard shortcuts: `F5` refreshes, `Ctrl+Enter` commits, `Esc` closes the open diff or dialog.

## Tests

```bash
cargo test
```

The tests run the git layer against throwaway repositories in the temp folder (log, refs and status
parsing, hunk staging, graph layout) and against a local bare repository standing in for the server
(remotes, pushing and deleting tags, upstream and "gone" branches, forced delete and its restore, skipping
during a rebase, identity at the project level, merge options), and the safety net (undo of commits,
branch changes, discards with their backups, hard resets, merges into another branch and stashes; backup
purge; the reflog in words), and phase 3 (history edits without an editor, refusals, adding to an earlier
commit, the sequence-editor mode, conflict blocks, picked lines and real zdiff3 conflicts with branch
names, deleted and binary conflicts, worktrees
added, listed, removed and pruned, LFS tracking, locks and sizes), and phases 4 and 5 (staging lines,
comparing, content search, paging, advanced stash, copying commits, bisect, `rebase --onto`, clone options
and cleanup, sparse-checkout, patches, signatures, maintenance, commit options, submodules). One extra test lists the open pull requests of a public GitHub
repository; it needs network access, so it is ignored by default. Run it with:

```bash
cargo test -- --ignored
```

## Project layout

| File | Role |
| --- | --- |
| `src/main.rs` | Entry point and command-line arguments |
| `src/app.rs` | Application state, action queue and the git operations behind every button |
| `src/git.rs` | Thin layer over the `git` command line |
| `src/graph.rs` | Lane layout for the commit graph |
| `src/diff.rs` | Unified diff parsing into hunks |
| `src/preview.rs` | Before / after image rendering |
| `src/forge.rs` | Pull requests on GitHub, GitLab, Bitbucket and Azure DevOps |
| `src/access.rs` | Credentials and SSH keys for private repositories |
| `src/theme.rs` | Color palettes (Vemark light and dark, extra presets mapped onto them) and fonts |
| `src/ui*.rs` | Window, sidebar, graph and detail panels |
| `src/demo.rs` | Built-in sample repository |
| `src/icons.rs` | Draws the SVG icons, tinted with the theme colour |
| `assets/icons/`, `assets/brand/` | Icons, logo and app icon, exported as SVG from the Figma icon sheet |
| `build.rs` | Turns the app icon into the Windows `.exe` icon |
| `installer/` | Windows installer (Inno Setup script and `build.ps1`) |
| `docs/` | The presentation video and its poster |
