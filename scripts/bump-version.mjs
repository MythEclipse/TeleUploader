// Semver bump driven by the commits about to be pushed.
//
// PORTED FROM 9router (`scripts/bump-version.mjs`). The mechanism is identical on
// purpose — one local hook decides the version, commits it, and every tracked
// manifest moves together — because CI-owned versioning had two defects here:
//
//   1. DRIFT. `.semrel/prepare.mjs` bumped ONLY the root `package.json`, so after
//      1.12.19 the root said 1.12.19 while `apps/api` and `apps/web` were still
//      frozen on 1.2.9. 9router's script carries a comment about exactly this
//      ("Bumping only the root left apps/web on 4.2.0 for the whole 5.x line, and
//      the dashboard read that file"). This file writes every manifest that has a
//      version, so the three can never disagree again.
//   2. INVISIBILITY. The version was derived inside GitHub Actions, so nothing on
//      the workstation could tell you what the next release would be, and a
//      release that produced no version looked the same as one that failed. The
//      bump now happens in `pre-push`, where you can see it.
//
// RULES, in precedence order:
//   1. a `BREAKING CHANGE:` footer or a `type!:` subject -> major
//   2. any `feat:` commit in the push range               -> minor
//   3. otherwise                                          -> patch
//
// That is the CONVENTIONAL mapping, and it is deliberately NOT 9router's
// ("any feat: -> major"). 9router is at 25.0.0 because of its rule; this repo is
// at 1.12.x and its published image tags follow feat->minor, so copying the rule
// verbatim would publish 2.0.0 for the next feature commit and silently claim a
// compatibility break that never happened. If the 9router rule is wanted after
// all, it is the single line in `bumpKind()`.
//
// Run manually (`pnpm run bump`) and by the lefthook pre-push hook. Safe to
// re-run: when the newest commit already carries exactly the bump this range
// asks for, the script exits 0 instead of bumping a second time.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const projectRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

/** The commit message the bumped version must be committed under. */
const BUMP_SUBJECT = "chore: adjust package.json version (bump)";
const BLOCK_PUSH_AFTER_BUMP = process.argv.includes("--block-push-after-bump");

/** Run git, returning stdout, or "" when the command fails. */
function git(args) {
	try {
		return execFileSync("git", args, {
			cwd: projectRoot,
			encoding: "utf8",
			stdio: ["ignore", "pipe", "ignore"],
		}).trim();
	} catch {
		return "";
	}
}

/** Resolve the remote-tracking ref this branch pushes to. */
function upstreamRef(branch) {
	const configured = git([
		"rev-parse",
		"--abbrev-ref",
		"--symbolic-full-name",
		`${branch}@{upstream}`,
	]);
	if (configured) return configured;
	return `origin/${branch}`;
}

/** Full commit messages (subject + body) in the push range, oldest first. */
function pendingMessages(base, branch) {
	const range = base ? `${base}...${branch}` : branch;
	return git(["log", "--format=%B%x00", range])
		.split("\x00")
		.map((message) => message.trim())
		.filter(Boolean);
}

/** Subject lines of the commits in the push range, oldest first. */
function pendingSubjects(base, branch) {
	const range = base ? `${base}...${branch}` : branch;
	return git(["log", "--format=%s", range])
		.split("\n")
		.map((line) => line.trim())
		.filter(Boolean);
}

/** Repo-relative paths touched in the push range. */
function pendingFiles(base, branch) {
	const range = base ? `${base}...${branch}` : branch;
	return git(["diff", "--name-only", range])
		.split("\n")
		.map((line) => line.trim())
		.filter(Boolean);
}

/** Read a manifest by its repo-relative path. */
function readManifest(file) {
	return JSON.parse(readFileSync(resolve(projectRoot, file), "utf8"));
}

/**
 * Every tracked manifest that carries a version, root first.
 *
 * `git ls-files` is the source rather than a glob: it lists tracked files only,
 * so node_modules and build output can never enter the sweep.
 */
function versionedManifests() {
	const manifests = git(["ls-files"])
		.split("\n")
		.filter((file) => file === "package.json" || file.endsWith("/package.json"))
		.filter((file) => typeof readManifest(file).version === "string");

	// Cargo.toml is a manifest too, and it is the one that matters most: `env!(
	// CARGO_PKG_VERSION)` is what /health reports, so a bump that skipped it would ship
	// a binary claiming the previous release while every package.json said otherwise.
	if (git(["ls-files", "Cargo.toml"])) manifests.push("Cargo.toml");

	// package-lock.json carries the root version twice and npm rewrites it on every
	// install. Leaving it out is what made the first `npm ci` after each release leave a
	// dirty tree.
	if (git(["ls-files", "package-lock.json"])) manifests.push("package-lock.json");
	return manifests.sort((a, b) =>
		a === "package.json" ? -1 : b === "package.json" ? 1 : a.localeCompare(b)
	);
}

/**
 * Validate a version write and return the text it WOULD produce.
 *
 * Split from the write itself so `main()` can validate every manifest before
 * writing any of them — a partial bump is worse than no bump. See the comment at
 * the call site.
 *
 * NOT a `JSON.parse` -> `JSON.stringify` round-trip, and that is the whole point.
 * The previous version of this function refused any manifest that was not
 * canonical 2-space JSON, which is what 9router's copy does — and it broke the
 * moment it met this repo's own tooling: Biome (root `biome.json`,
 * `indentStyle: "tab"`) rewrites `package.json` with TAB indentation on every
 * `pre-commit`, so the guard rejected a file the repo had just formatted, and the
 * bump died with
 *
 *   Error: apps/api/package.json is not canonical 2-space JSON
 *
 * The invariant that actually matters is not "the file is 2-space indented", it
 * is "the bump commit changes exactly one line per manifest". So: replace the
 * value textually, then PROVE the result parses, carries the new version, and
 * differs on one line only. That holds for any indentation a formatter chooses.
 *
 * @param file - Repo-relative manifest path.
 * @param version - The version to write.
 * @returns `{ file, changed, updated }`; `updated` is the full new file text.
 */
function planVersionWrite(file, version) {
	const path = resolve(projectRoot, file);
	const original = readFileSync(path, "utf8");
	const pkg = JSON.parse(original);
	if (pkg.version === version) return { file, changed: false, updated: original };

	// The FIRST `"version": "..."` in a package.json is the top-level one; a
	// dependency is always written `"pkg": "version"`, never as a `version` key.
	const updated = original.replace(/("version"\s*:\s*)"[^"]*"/, `$1"${version}"`);
	if (updated === original) {
		throw new Error(`${file} has a version field that could not be located textually`);
	}

	// Prove the edit landed rather than trusting the regex.
	let parsed;
	try {
		parsed = JSON.parse(updated);
	} catch {
		throw new Error(`${file} would stop being valid JSON after the version edit`);
	}
	if (parsed.version !== version) {
		throw new Error(
			`${file}: expected the edit to set version ${version}, read back ${parsed.version}`
		);
	}

	// One line changed, or the bump commit hides its own purpose in noise.
	const before = original.split("\n");
	const after = updated.split("\n");
	if (before.length !== after.length) {
		throw new Error(`${file}: the version edit changed the line count`);
	}
	const changed = before.filter((line, index) => line !== after[index]);
	if (changed.length !== 1) {
		throw new Error(`${file}: the version edit touched ${changed.length} lines, expected 1`);
	}

	return { file, changed: true, updated };
}

/**
 * Plan a version write for Cargo.toml.
 *
 * Same invariants as the JSON path — one line changed, value provably landed — but the
 * syntax is TOML, so the `[package]` section is the only place a bare `version = "…"` line
 * can appear. A dependency's version lives inside `foo = { version = "…" }` or a
 * `[dependencies.foo]` table, neither of which matches the anchored pattern below.
 *
 * @param file - Repo-relative manifest path (always "Cargo.toml").
 * @param version - The version to write.
 */
function planCargoVersionWrite(file, version) {
	const path = resolve(projectRoot, file);
	const original = readFileSync(path, "utf8");

	// The first `version = "…"` after `[package]` is the crate's own version.
	const packageStart = original.indexOf("[package]");
	if (packageStart === -1) throw new Error(`${file} has no [package] section`);

	const before = original.slice(0, packageStart);
	const section = original.slice(packageStart);
	const match = section.match(/^(version\s*=\s*)"([^"]*)"/m);
	if (!match) throw new Error(`${file} has no version field in [package]`);
	if (match[2] === version) return { file, changed: false, updated: original };

	const replaced = section.replace(/^(version\s*=\s*)"[^"]*"/m, `$1"${version}"`);
	const updated = before + replaced;
	if (updated === original) {
		throw new Error(`${file} has a version field that could not be located textually`);
	}

	const beforeLines = original.split("\n");
	const afterLines = updated.split("\n");
	if (beforeLines.length !== afterLines.length) {
		throw new Error(`${file}: the version edit changed the line count`);
	}
	const changed = beforeLines.filter((line, index) => line !== afterLines[index]);
	if (changed.length !== 1) {
		throw new Error(`${file}: the version edit touched ${changed.length} lines, expected 1`);
	}

	return { file, changed: true, updated };
}

/**
 * Plan a version write for `package-lock.json`.
 *
 * ## Why the lockfile is part of the bump
 *
 * A lockfile records the root package's version twice — top level and under
 * `packages[""]` — and `npm ci`/`npm install` REWRITES both from `package.json` on every run.
 * The bump script used to skip it, so after every release the lockfile still named the
 * previous version and the first `npm ci` on a workstation left the tree dirty with a change
 * nobody had made. Measured: at 2.1.8 the lockfile still said `2.0.15`, six releases behind.
 *
 * A dirty tree after an install is not cosmetic — it is the difference between "the
 * lockfile is in sync with the manifest" and "it is not", and CI cannot tell an intentional
 * lockfile change from this drift.
 *
 * @param file - Repo-relative manifest path (always "package-lock.json").
 * @param version - The version to write.
 */
function planLockVersionWrite(file, version) {
	const path = resolve(projectRoot, file);
	const original = readFileSync(path, "utf8");
	if (JSON.parse(original).version === version) return { file, changed: false, updated: original };

	// Two occurrences, and only the two that belong to the root package: the top-level
	// `"version"` and the one inside `"packages": { "": { ... } }`. A dependency's version is
	// always written as `"pkg": "x.y.z"`, never as a `version` key, and a nested package's
	// entry is keyed by path (`"node_modules/foo": { "version": ... }`), so replacing the first
	// two occurrences is exact rather than approximate.
	let seen = 0;
	const updated = original.replace(/("version"\s*:\s*)"[^"]*"/g, (match, prefix) => {
		seen += 1;
		return seen <= 2 ? `${prefix}"${version}"` : match;
	});

	const parsed = JSON.parse(updated);
	if (parsed.version !== version) {
		throw new Error(`${file}: expected the edit to set version ${version}, read back ${parsed.version}`);
	}
	if (parsed.packages?.[""]?.version !== version) {
		throw new Error(`${file}: the root package entry still reads ${parsed.packages?.[""]?.version}`);
	}

	const before = original.split("\n");
	const after = updated.split("\n");
	if (before.length !== after.length) throw new Error(`${file}: the version edit changed the line count`);
	const changed = before.filter((line, index) => line !== after[index]);
	if (changed.length !== 2) {
		throw new Error(`${file}: the version edit touched ${changed.length} lines, expected 2`);
	}

	return { file, changed: true, updated };
}

/** Plan a write for whichever manifest kind a path names. */
function planWrite(file, version) {
	if (file === "Cargo.toml") return planCargoVersionWrite(file, version);
	if (file === "package-lock.json") return planLockVersionWrite(file, version);
	return planVersionWrite(file, version);
}

/**
 * Decide the bump kind from the push range.
 *
 * @param messages - Full commit messages (bodies included, for the footer).
 * @returns `"major"`, `"minor"` or `"patch"`.
 */
function bumpKind(messages) {
	// A `BREAKING CHANGE:` / `BREAKING-CHANGE:` footer, or a `type!:` subject.
	// The footer is matched anywhere in the body because that is where the
	// convention puts it; the `!` is matched only in the subject position so a
	// `!` inside prose cannot trigger a major release.
	if (messages.some((message) => /(^|\n)BREAKING[ -]CHANGE:/.test(message))) return "major";
	if (messages.some((message) => /^[a-z]+(\([^)]*\))?!:/.test(message.split("\n")[0] ?? ""))) {
		return "major";
	}
	if (messages.some((message) => /^feat(\([^)]*\))?:/.test(message.split("\n")[0] ?? ""))) {
		return "minor";
	}
	return "patch";
}

function nextVersion(current, kind) {
	const [major, minor, patch] = current.split(".").map(Number);
	if ([major, minor, patch].some((part) => Number.isNaN(part))) {
		throw new Error(`Unparsable version in package.json: ${current}`);
	}
	if (kind === "major") return `${major + 1}.0.0`;
	if (kind === "minor") return `${major}.${minor + 1}.0`;
	return `${major}.${minor}.${patch + 1}`;
}

/**
 * True when HEAD is the bump commit for this very range AND every manifest actually carries
 * the current version.
 *
 * ## Why the version check is not redundant
 *
 * The message-and-file check alone was not enough. A bump commit that skipped a manifest —
 * `package-lock.json`, before it was in the sweep — leaves that manifest on the previous
 * version while HEAD still looks like a completed bump, so the next push skipped and the
 * drift survived every release. Measured: the lockfile was six releases behind (2.0.15 at
 * package 2.1.8) precisely because of this.
 *
 * A manifest that disagrees with `package.json` means the bump is INCOMPLETE, and an
 * incomplete bump owes another one. That is drift, and drift is what this script exists to
 * eliminate.
 */
function bumpAlreadyApplied(branch, manifests) {
	if (git(["log", "-1", "--format=%s", branch]) !== BUMP_SUBJECT) return false;

	const bumped = git(["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD", branch])
		.split("\n")
		.filter(Boolean)
		.every((file) => manifests.includes(file));
	if (!bumped) return false;

	// Every manifest must agree with the root. `Cargo.toml` and `package-lock.json` are read
	// through their own planners' shape, so the comparison is on the version each one exposes.
	const current = readManifest("package.json").version;
	return manifests.every((file) => manifestVersion(file) === current);
}

/** The version a manifest currently declares, or `null` when it cannot be read. */
function manifestVersion(file) {
	try {
		if (file === "Cargo.toml") {
			const text = readFileSync(resolve(projectRoot, file), "utf8");
			const section = text.slice(text.indexOf("[package]"));
			return section.match(/^(version\s*=\s*)"([^"]*)"/m)?.[2] ?? null;
		}
		return JSON.parse(readFileSync(resolve(projectRoot, file), "utf8")).version ?? null;
	} catch {
		return null;
	}
}

function main() {
	const manifests = versionedManifests();
	const current = readManifest("package.json").version;

	const branch = git(["rev-parse", "--abbrev-ref", "HEAD"]);
	if (!branch || branch === "HEAD") {
		console.error("[bump] Detached HEAD — cannot determine what is being pushed. Skipping.");
		process.exit(0);
	}

	const base = upstreamRef(branch);
	if (!git(["rev-parse", "--verify", "--quiet", base])) {
		// The branch has never been pushed. There is no range to compare against, so
		// any bump here would be guessed from the entire history. Nothing to do.
		console.log(`[bump] No upstream ${base} yet - first push of this branch. Skipping.`);
		return;
	}

	const messages = pendingMessages(base, branch);
	const subjects = pendingSubjects(base, branch);
	const files = pendingFiles(base, branch);
	const kind = bumpKind(messages);

	// Re-bumping an already-bumped range would skip a release number, and the
	// pre-push hook always runs after the bump commit was made.
	if (bumpAlreadyApplied(branch, manifests)) {
		console.log(
			`[bump] HEAD is already the bump commit for this range (${subjects.length} pending commit(s), ${files.length} changed file(s) vs ${base}). No change.`
		);
		return;
	}

	const target = nextVersion(current, kind);

	// PLAN ALL WRITES BEFORE MAKING ANY OF THEM.
	//
	// `manifests.filter((file) => writeVersion(file, target))` wrote each file as it
	// went, so a manifest that failed its validation left the ones before it already
	// rewritten on disk — a half-bumped tree with the root on the new version and an
	// app still on the old one, which is precisely the drift this script exists to
	// prevent. `writeVersion` is split so the validation pass can run over every
	// manifest first and nothing is written unless all of them pass.
	const planned = manifests.map((file) => planWrite(file, target));
	const written = planned.filter((entry) => entry.changed).map((entry) => entry.file);
	for (const entry of planned) {
		if (entry.changed) writeFileSync(resolve(projectRoot, entry.file), entry.updated);
	}

	// REFRESH Cargo.lock IN THE SAME COMMIT.
	//
	// Cargo.lock records the crate's own version in its `[[package]] name =
	// "teleuploader"` entry. Editing Cargo.toml without regenerating it leaves the
	// lockfile describing the PREVIOUS release, and `cargo build --locked` then fails
	// with "cannot update the lock file because --locked was passed to prevent this".
	// That is exactly how the deploy job broke: the bump commit changed Cargo.toml and
	// shipped a stale lockfile, so every CI build refused to resolve.
	//
	// `cargo update --workspace` rewrites only the workspace members' own versions and
	// leaves every dependency pin alone — `cargo update` without it would bump the whole
	// dependency graph, which is a different change and not this script's job.
	if (written.includes("Cargo.toml")) {
		const lockPath = resolve(projectRoot, "Cargo.lock");
		if (existsSync(lockPath)) {
			const lockBefore = readFileSync(lockPath, "utf8");
			try {
				execFileSync("cargo", ["update", "--workspace", "--offline"], {
					cwd: projectRoot,
					stdio: ["ignore", "ignore", "inherit"],
				});
			} catch {
				// --offline fails when the registry cache is cold. Retry with the network,
				// because a stale lockfile is worse than a fetch.
				execFileSync("cargo", ["update", "--workspace"], {
					cwd: projectRoot,
					stdio: ["ignore", "ignore", "inherit"],
				});
			}
			const lockAfter = readFileSync(lockPath, "utf8");
			if (lockAfter !== lockBefore) {
				// Prove the only change is our own version. A dependency moved by accident
				// is a supply-chain change smuggled into a version bump.
				const before = lockBefore.split("\n");
				const after = lockAfter.split("\n");
				if (before.length !== after.length) {
					throw new Error("Cargo.lock changed shape, not just the crate version");
				}
				// The lockfile's self-entry is
				//     [[package]]
				//     name = "teleuploader"
				//     version = "x.y.z"
				// so the only line that may move is that version, and only to the new one.
				// `cargo update --workspace` rewrites exactly that and leaves every
				// dependency pin alone; anything else it touched is a change this script
				// must not smuggle into a version bump.
				// Compare the NEW value at each changed index: the line that moved is the
				// version inside the lockfile's own `[[package]] name = "teleuploader"` entry,
				// and it must now read the target.
				const changedIndexes = before
					.map((line, index) => (line !== after[index] ? index : -1))
					.filter((index) => index !== -1);
				const expectedLine = `version = "${target}"`;
				const landed = changedIndexes.map((index) => after[index].trim());
				if (landed.length !== 1 || landed[0] !== expectedLine) {
					throw new Error(
						`Cargo.lock changed ${landed.length} line(s) (${JSON.stringify(landed)}); ` +
							`expected exactly one, ${JSON.stringify(expectedLine)}`,
					);
				}
				written.push("Cargo.lock");
				console.log(`[bump]   Cargo.lock (crate version only)`);
			}
		}
	}

	// The denominator is the MANIFEST count, not `written.length`: Cargo.lock is part of
	// the bump but it is not a manifest, and counting it produced "4/3 manifest(s)".
	const manifestWrites = written.filter((file) => manifests.includes(file));
	console.log(
		`[bump] ${current} -> ${target} (${kind}) — ${manifestWrites.length}/${manifests.length} manifest(s)`
	);
	for (const file of written) console.log(`[bump]   ${file}`);
	console.log(`[bump] ${subjects.length} pending commit(s), ${files.length} changed file(s) vs ${base}`);
	for (const subject of subjects) console.log(`[bump]   - ${subject}`);

	// Commit it here rather than printing an instruction. The hook runs on
	// pre-push: the push is already in flight, so a version left in the working
	// tree ships as the OLD number and stays behind as dirt that the next push
	// bumps again from the stale base. An unstaged bump is an unshipped bump.
	// `written` rather than `manifests`: Cargo.lock is part of the bump when Cargo.toml
	// moved, and leaving it unstaged is what shipped a stale lockfile to CI.
	execFileSync("git", ["add", ...new Set([...manifests, ...written])], {
		cwd: projectRoot,
		stdio: ["ignore", "ignore", "inherit"],
	});
	execFileSync("git", ["commit", "-m", BUMP_SUBJECT, "--no-verify"], {
		cwd: projectRoot,
		stdio: ["ignore", "ignore", "inherit"],
	});
	console.log(`[bump] Committed ${target} as "${BUMP_SUBJECT}".`);

	// Tag the bump commit, locally. This is the ONE deliberate difference from
	// 9router, and it exists because of what this repo has that 9router's bump
	// script does not know about: a GHCR image lane keyed on `v*` tags. Without a
	// tag there is nothing for release.yml to build, so removing semantic-release
	// would silently kill image publishing.
	//
	// Annotated, not lightweight: `git describe` needs the tag object to name the
	// release, and the message is what shows up in `git tag -n`.
	//
	// Idempotent on purpose. A re-run after a stopped push must not fail because
	// the tag it just created is still there.
	if (!git(["rev-parse", "--verify", "--quiet", `refs/tags/v${target}`])) {
		execFileSync("git", ["tag", "-a", `v${target}`, "-m", `v${target}`], {
			cwd: projectRoot,
			stdio: ["ignore", "ignore", "inherit"],
		});
		console.log(`[bump] Tagged v${target}. Push it with \`git push --follow-tags\` to publish.`);
	}

	if (BLOCK_PUSH_AFTER_BUMP) {
		console.error(
			"[bump] Version bump committed. Push stopped once so the bump commit is included on the next push."
		);
		process.exitCode = 1;
	}
}

main();
