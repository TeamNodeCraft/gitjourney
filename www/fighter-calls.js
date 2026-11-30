// gitFighter's announcer, in git's own language: what the banner shows (`text`, upper-cased by its
// CSS) and what the voice says (`say`) for each moment of a fight, in one place, so the two never
// disagree. www/fighter.js puts up the banner, www/fighter-audio.js speaks.

/** The calls, by moment. Each gives { text, say }; a function takes what the moment needs. */
export const CALLS = {
  /** a round starts: a branch of its own */
  round: (n) => ({ text: `git checkout -b round-${n}`, say: `Round ${n}. New branch.` }),
  /** the arena opens: everyone's branches merged at once */
  royal: () => ({ text: 'git merge -s octopus', say: 'Battle royal! Octopus merge!' }),
  /** the arena: someone wiped out is out, their branch deleted */
  eliminated: (name) => ({ text: `git branch -D ${name}`, say: `${name} is eliminated! Branch deleted!` }),
  /** then they go at it */
  fight: () => ({ text: 'MERGE CONFLICT!', say: 'Merge conflict!' }),
  /** a wipe-out: none of their files left; with all of the winner's still theirs, a clean tree */
  wipeOut: (perfect) => (perfect
    ? { text: 'WORKING TREE CLEAN', say: 'Working tree clean! Wiped out!' }
    : { text: 'WIPED OUT', say: 'Wiped out! Every file overwritten.' }),
  /** the final bell */
  winner: (name) => ({ text: `${name} WINS`, say: `Merged into main. ${name} wins!` }),
  draw: () => ({ text: 'NOTHING TO MERGE', say: 'Nothing to merge. A draw.' }),
  /** a full meter (ten commits' charge) spent in one: squashed together */
  super: () => ({ text: 'SQUASH!', say: 'Squash!' }),
  forcepush: () => ({ text: 'git push --force', say: 'Force push!' }),
  rebase: () => ({ text: 'git rebase', say: 'Rebase!' }),
  revert: () => ({ text: 'git revert', say: 'Revert!' }),
  /** reverting your own commit */
  undo: () => ({ text: 'git revert HEAD', say: 'Revert head!' }),
  hotfix: () => ({ text: 'HOTFIX', say: 'Hotfix!' }),
  /** a typo fix, an "oops", a fixup! */
  fumble: () => ({ text: 'fixup!', say: 'Fix up!' }),
  /** overwrites with no reply between */
  streak: (n) => ({ text: `${n} OVERWRITES IN A ROW`, say: `${n} in a row!` }),
};
