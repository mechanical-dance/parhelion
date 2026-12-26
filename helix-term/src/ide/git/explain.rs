//! What went wrong, in plain words. Git's own words are shown with these.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Doing {
    Commit,
    Push,
    Pull,
    PullRequest,
}

impl Doing {
    pub fn failed(self) -> &'static str {
        match self {
            Doing::Commit => "Commit failed",
            Doing::Push => "Push failed",
            Doing::Pull => "Pull failed",
            Doing::PullRequest => "No pull request was created",
        }
    }
}

fn complaint(line: &str) -> bool {
    line.starts_with("fatal: ") || line.starts_with("error: ")
}

/// What the program's output means.
pub fn plain(doing: Doing, out: &str) -> String {
    let has = |words: &str| out.contains(words);
    let why = if has("index.lock") {
        "another git is at work in this repository (index.lock)"
    } else if has("Please tell me who you are") {
        "git doesn't know your name and email yet"
    } else if has("failed to sign") || has("gpg failed") {
        "git could not sign the commit"
    } else if has("gh auth login") {
        "gh is not signed in. Run gh auth login in the terminal (F3)"
    } else if has("a pull request for branch") && has("already exists") {
        "this branch already has one"
    } else if has("No commits between") {
        "the branch has no commits that the base doesn't have"
    } else if has("terminal prompts disabled")
        || has("could not read Username")
        || has("Authentication failed")
        || has("Permission denied (publickey")
        || has("Host key verification failed")
    {
        "git could not sign in to the remote. Do it once in the terminal (F3)"
    } else if has("Could not resolve host") || has("unable to access") {
        "the remote could not be reached"
    } else if has("[remote rejected]") || has("pre-receive hook declined") {
        "the remote refused it"
    } else if has("[rejected]") || has("non-fast-forward") || has("fetch first") {
        "the remote has commits you don't have. Pull first (Cmd+T)"
    } else if has("Need to specify how to reconcile") || has("Not possible to fast-forward") {
        "your branch and the remote have both moved, and git isn't set to join them. \
         In the terminal: git config pull.rebase false (merge) or true (rebase)"
    } else if has("would be overwritten") {
        "your uncommitted changes would be overwritten. Commit them first"
    } else if has("no tracking information") {
        "this branch has no upstream to pull from. Push it first (Cmd+Shift+K)"
    } else if has("upstream branch of your current branch does not match") {
        "the upstream branch has a different name, so git won't guess where to push"
    } else if has("unmerged files") || has("You have not concluded your merge") {
        "a merge is not finished. Resolve the conflicts and commit (Cmd+K)"
    } else if has("does not appear to be a git repository") || has("Could not read from remote") {
        "the remote could not be read"
    } else if has("nothing to commit") || has("no changes added to commit") {
        "there is nothing to commit"
    } else if has("would make") && has("empty") {
        "amending would leave the commit empty"
    } else if doing == Doing::Commit && !out.lines().any(complaint) {
        // Git says what is wrong itself; only a hook stops it with words of its own.
        "a hook stopped it"
    } else if doing == Doing::Push && has("failed to push some refs") {
        "a pre-push hook stopped it"
    } else {
        // Git's own complaint, or else its last words.
        let line = |prefix: &str| out.lines().find_map(|l| l.strip_prefix(prefix));
        line("fatal: ")
            .or_else(|| line("error: "))
            .or_else(|| out.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("git said nothing")
            .trim()
    };
    format!("{}: {why}", doing.failed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_said_plainly() {
        let rejected = " ! [rejected]        main -> main (fetch first)\n\
                        error: failed to push some refs to '../remote'\n";
        assert!(plain(Doing::Push, rejected).ends_with("Pull first (Cmd+T)"));
        let hook = " ! [remote rejected] main -> main (pre-receive hook declined)\n";
        assert!(plain(Doing::Push, hook).ends_with("the remote refused it"));
        assert_eq!(
            plain(Doing::Commit, "lint: a.rs is wrong\n"),
            "Commit failed: a hook stopped it"
        );
        assert_eq!(
            plain(Doing::Commit, "hint\nfatal: bad thing\nmore\n"),
            "Commit failed: bad thing"
        );
    }
}
