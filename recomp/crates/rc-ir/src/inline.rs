// SPDX-License-Identifier: MIT
//! Small functions put in place of the calls to them. The games call functions of a few
//! instructions tens of thousands of times a frame; around each call the translated code writes
//! all registers to memory and reads them back, which costs more than the function does.
//!
//! What the guest can see stays the same: the return address is still written to its stack.

use std::collections::{HashMap, HashSet};

use crate::{BinOp, Expr, Function, Insn, Reg, Stmt, Term, ESP, W};

/// The most instructions of a function that is put in place.
const SMALL: usize = 32;
/// The most instructions a function may grow to by it.
const LARGE: usize = 4000;
/// How often: after the first time, a function that only calls a small one may be small itself.
const ROUNDS: usize = 2;
/// Where the copies' instructions are numbered from, in each function: no guest code is there.
const COPIES: u32 = 0xf000_0000;

/// Whether `f` can stand in place of a call: small, left only by returning, its instructions one
/// after the other, and nothing in it that is known by its address.
fn fits(f: &Function) -> bool {
    let here: HashSet<u32> = f.insns.iter().map(|i| i.addr).collect();
    f.insns.len() <= SMALL
        && here.contains(&f.addr)
        && f.insns.iter().enumerate().all(|(k, i)| {
            let falls = || f.insns.get(k + 1).is_some_and(|n| n.addr == i.next());
            plain(&i.stmts)
                && match &i.term {
                    Term::Next => falls(),
                    Term::Jump(t) => here.contains(t),
                    Term::Branch(_, t) => here.contains(t) && falls(),
                    Term::Ret(_) => true,
                    _ => false,
                }
        })
}

fn plain(stmts: &[Stmt]) -> bool {
    stmts.iter().all(|s| match s {
        Stmt::If(_, body) | Stmt::Loop(body) => plain(body),
        Stmt::Trap(_) | Stmt::Point(_) | Stmt::Helper(_) => false,
        _ => true,
    })
}

fn move_esp(op: BinOp, by: u32) -> Stmt {
    let esp = Reg::d(ESP);
    Stmt::SetReg(esp, Expr::bin(op, W::B32, Expr::Reg(esp), Expr::c32(by)))
}

/// Append a copy of `g`, numbered from `at`, that goes on at `ret`. Returns its entry.
fn copy(g: &Function, at: &mut u32, ret: u32, out: &mut Vec<Insn>) -> u32 {
    let mut new = HashMap::new();
    for i in &g.insns {
        new.insert(i.addr, *at);
        *at += u32::from(i.len);
    }
    for i in &g.insns {
        let mut i = i.clone();
        i.addr = new[&i.addr];
        match &mut i.term {
            Term::Jump(t) | Term::Branch(_, t) => *t = new[t],
            Term::Ret(n) => {
                i.stmts.push(move_esp(BinOp::Add, 4 + u32::from(*n)));
                i.term = Term::Jump(ret);
            }
            _ => {}
        }
        out.push(i);
    }
    new[&g.addr]
}

/// Put the small functions among `functions` (sorted by address) in place of the calls to them.
/// They stay, for calls through an address.
pub fn small_functions(functions: &mut [Function]) {
    let mut next: HashMap<u32, u32> = HashMap::new();
    for _ in 0..ROUNDS {
        let small: HashMap<u32, Function> = functions
            .iter()
            .filter(|f| fits(f))
            .map(|f| (f.addr, f.clone()))
            .collect();
        for f in functions.iter_mut() {
            let here: HashSet<u32> = f.insns.iter().map(|i| i.addr).collect();
            let wanted = |i: &Insn| match &i.term {
                Term::Call { target, .. } if *target != f.addr && here.contains(&i.next()) => {
                    small.get(target)
                }
                _ => None,
            };
            if !f.insns.iter().any(|i| wanted(i).is_some()) {
                continue;
            }
            let at = next.entry(f.addr).or_insert(COPIES);
            let mut size = f.insns.len();
            let mut out = Vec::with_capacity(size * 2);
            for i in &f.insns {
                let (Some(g), Term::Call { ret, .. }) = (wanted(i), &i.term) else {
                    out.push(i.clone());
                    continue;
                };
                if size + g.insns.len() > LARGE {
                    out.push(i.clone());
                    continue;
                }
                size += g.insns.len();
                let mut call = i.clone();
                call.stmts.push(move_esp(BinOp::Sub, 4));
                call.stmts
                    .push(Stmt::Store(Expr::Reg(Reg::d(ESP)), Expr::c32(*ret)));
                let k = out.len();
                out.push(call);
                let entry = copy(g, at, i.next(), &mut out);
                out[k].term = Term::Jump(entry);
            }
            f.insns = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insn(addr: u32, term: Term) -> Insn {
        Insn {
            addr,
            len: 5,
            text: String::new(),
            stmts: Vec::new(),
            term,
        }
    }

    fn function(insns: Vec<Insn>) -> Function {
        Function {
            addr: insns[0].addr,
            insns,
            labels: Vec::new(),
        }
    }

    fn call(addr: u32, target: u32) -> Insn {
        let ret = addr + 5;
        insn(addr, Term::Call { target, ret })
    }

    /// Follow the jumps and calls of `functions[0]` to its return, with the bytes it moves the
    /// stack pointer by.
    fn run(functions: &[Function]) -> (usize, i64) {
        let (mut calls, mut esp) = (0, 0i64);
        let f = &functions[0];
        let mut at = f.addr;
        loop {
            let i = f
                .insns
                .iter()
                .find(|i| i.addr == at)
                .expect("an instruction");
            for s in &i.stmts {
                if let Stmt::SetReg(_, Expr::Bin(op, _, _, by)) = s {
                    let Expr::Const(_, by) = **by else { panic!() };
                    esp += if *op == BinOp::Add {
                        by as i64
                    } else {
                        -(by as i64)
                    };
                }
            }
            at = match i.term {
                Term::Next => i.next(),
                Term::Jump(t) => t,
                Term::Call { ret, .. } => {
                    calls += 1;
                    ret
                }
                Term::Ret(_) => return (calls, esp),
                _ => panic!(),
            };
        }
    }

    #[test]
    fn a_wrapper_and_what_it_calls_go_in_place() {
        let mut program = [
            function(vec![
                call(0x100, 0x200),
                call(0x105, 0x200),
                insn(0x10a, Term::Ret(0)),
            ]),
            function(vec![call(0x200, 0x300), insn(0x205, Term::Ret(0))]),
            function(vec![insn(0x300, Term::Next), insn(0x305, Term::Ret(8))]),
        ];
        assert_eq!(run(&program).0, 2);
        small_functions(&mut program);
        // Each `ret 8` takes its arguments with it; the return addresses cancel out.
        assert_eq!(run(&program), (0, 16));
        // No two instructions at one address.
        let at: HashSet<u32> = program[0].insns.iter().map(|i| i.addr).collect();
        assert_eq!(at.len(), program[0].insns.len());
    }

    #[test]
    fn what_cannot_stand_in_place_stays_a_call() {
        let mut point = insn(0x300, Term::Ret(0));
        point.stmts.push(Stmt::Point(0x300));
        let mut program = [
            function(vec![
                call(0x100, 0x100),
                call(0x105, 0x200),
                call(0x10a, 0x300),
                insn(0x10f, Term::Ret(0)),
            ]),
            // Goes on in another function.
            function(vec![insn(0x200, Term::Jump(0x900))]),
            // Known by its address.
            function(vec![point]),
        ];
        let before = program.clone();
        small_functions(&mut program);
        assert_eq!(program, before);
    }
}
