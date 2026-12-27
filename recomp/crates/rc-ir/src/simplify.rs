// SPDX-License-Identifier: MIT
//! What the back ends need not translate: flags nobody reads. An instruction sets up to six; most
//! are set again before anything looks at them. The back ends' own compilers find that out only
//! where setting them is unconditional, not after a shift by a variable count, which leaves them
//! as they are if the count is zero.

use std::collections::HashMap;

use crate::flags::{self, FlagUse};
use crate::{Function, Stmt, Term};

/// The flags live after the statements of each instruction of `f`.
fn live_after(f: &Function, u: &FlagUse) -> Vec<u8> {
    let returned = u.returned(f.addr);
    let at: HashMap<u32, usize> = f
        .insns
        .iter()
        .enumerate()
        .map(|(i, ins)| (ins.addr, i))
        .collect();
    let mut before = vec![0u8; f.insns.len()];
    let mut after = before.clone();
    loop {
        let mut moved = false;
        for (i, ins) in f.insns.iter().enumerate().rev() {
            // Into another function: what it reads, and what it returns for this one.
            let to = |t: u32| match at.get(&t) {
                Some(&j) => before[j],
                None => returned | u.at_entry(t),
            };
            let out = match &ins.term {
                Term::Next => to(ins.next()),
                Term::Jump(t) => to(*t),
                Term::Branch(c, t) => flags::reads(c) | to(*t) | to(ins.next()),
                // Flags are not handed to a called function; those read afterwards are its.
                Term::Call { .. } => 0,
                Term::CallIndirect { target, .. } => flags::reads(target),
                Term::Ret(_) => returned,
                Term::JumpIndirect(_) => flags::ALL,
                Term::JumpTable { target, cases } => cases
                    .iter()
                    .fold(flags::reads(target), |live, &t| live | to(t)),
                // Goes on with what follows in the text.
                Term::Stop => f.insns.get(i + 1).map_or(flags::ALL, |n| to(n.addr)),
            };
            after[i] = out;
            let new = flags::before(&ins.stmts, out);
            moved |= new != before[i];
            before[i] = new;
        }
        if !moved {
            return after;
        }
    }
}

/// Leave out of `stmts` the flags that are not among those `live` after them.
fn prune(stmts: &mut Vec<Stmt>, mut live: u8) {
    for i in (0..stmts.len()).rev() {
        let keep = match &mut stmts[i] {
            Stmt::SetFlag(f, _) => {
                let bit = flags::bit(*f);
                bit == 0 || live & bit != 0 // the direction flag is not followed
            }
            Stmt::If(_, body) => {
                prune(body, live);
                body.iter().any(|s| !matches!(s, Stmt::Let(..)))
            }
            _ => true,
        };
        if keep {
            live = flags::before(std::slice::from_ref(&stmts[i]), live);
        } else {
            stmts.remove(i);
        }
    }
}

/// `f` without the flags that nothing reads, in it or (as `u` knows) after it.
pub fn without_dead_flags(f: &Function, u: &FlagUse) -> Function {
    let live = live_after(f, u);
    let mut f = f.clone();
    for (ins, live) in f.insns.iter_mut().zip(live) {
        prune(&mut ins.stmts, live);
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Expr as E, Flag, Insn, Reg, W};

    fn set(f: Flag) -> Stmt {
        Stmt::SetFlag(f, E::c(W::B8, 1))
    }

    fn insn(addr: u32, stmts: Vec<Stmt>, term: Term) -> Insn {
        Insn {
            addr,
            len: 1,
            text: String::new(),
            stmts,
            term,
        }
    }

    fn pruned(insns: Vec<Insn>, visible: &[u32]) -> Vec<Vec<Stmt>> {
        let f = Function {
            addr: 1,
            insns,
            labels: Vec::new(),
        };
        let u = flags::analyze(std::slice::from_ref(&f), &visible.iter().copied().collect());
        let f = without_dead_flags(&f, &u);
        f.insns.into_iter().map(|i| i.stmts).collect()
    }

    #[test]
    fn only_what_is_read_stays() {
        // A shift's flags under its count's condition: one is read by the jump, round the loop.
        let count = || E::Reg(Reg::d(1));
        let shift = Stmt::If(count(), vec![set(Flag::Cf), set(Flag::Zf)]);
        let other = Stmt::If(count(), vec![set(Flag::Pf)]);
        let program = vec![
            insn(1, vec![shift, other], Term::Next),
            insn(2, vec![set(Flag::Df)], Term::Branch(E::Flag(Flag::Zf), 1)),
            insn(3, vec![set(Flag::Cf)], Term::Ret(0)),
        ];
        let left = pruned(program.clone(), &[]);
        assert_eq!(left[0], [Stmt::If(count(), vec![set(Flag::Zf)])]);
        assert_eq!(left[1], [set(Flag::Df)]);
        assert!(left[2].is_empty());
        // Callers that may read all of them: the first carry is replaced, the parity is not.
        let left = pruned(program, &[1]);
        assert_eq!(left[0].len(), 2);
        assert_eq!(left[0][0], Stmt::If(count(), vec![set(Flag::Zf)]));
        assert_eq!(left[2], [set(Flag::Cf)]);
    }

    #[test]
    fn a_flag_set_perhaps_does_not_replace_the_one_before() {
        let perhaps = Stmt::If(E::Reg(Reg::d(1)), vec![set(Flag::Cf)]);
        let all = vec![set(Flag::Cf), perhaps];
        let program = vec![insn(1, all.clone(), Term::Ret(0))];
        assert_eq!(pruned(program.clone(), &[1]), [all]);
        assert!(pruned(program, &[])[0].is_empty());
    }
}
