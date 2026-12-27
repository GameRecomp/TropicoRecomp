// SPDX-License-Identifier: MIT
//! x87 operations: the frequent ones as machine code on the registers in `rc_cpu`, the others as
//! a code and an argument for the runtime's FPU helper (`h_fpu` in runtime/rust/native.rs). Both
//! give the same results (`runtime/rust/x87.rs` says which).
//!
//! Code layout:
//!
//! | bits  | field |
//! |-------|-------|
//! | 0-7   | the operation (`OP_*`) |
//! | 8-11  | operand kind (`LOC_*`) |
//! | 12-15 | `st(i)` of the operand |
//! | 16-19 | which constant, arithmetic, unary or binary operation |
//! | 20-23 | destination `st(i)` of an arithmetic operation |
//! | 24-25 | pop (or number of pops of a compare) |
//!
//! The argument is the operand's guest address, or the value of `fldcw`.

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{AliasRegionData, InstBuilder, MemFlagsData, Type, Value, types};
use rc_ir::{Expr, FArith, FBinary, FConst, FLoc, FUnary, Fpu, W};

use super::{Emitter, helper, layout};

const OP_LOAD: u32 = 0;
const OP_CONST: u32 = 1;
const OP_STORE: u32 = 2;
const OP_ARITH: u32 = 3;
const OP_UNARY: u32 = 4;
const OP_BINARY: u32 = 5;
const OP_COMPARE: u32 = 6;
const OP_XCH: u32 = 7;
const OP_FREE: u32 = 8;
const OP_INCSTP: u32 = 9;
const OP_DECSTP: u32 = 10;
const OP_INIT: u32 = 11;
const OP_CLEX: u32 = 12;
const OP_LDCW: u32 = 13;
const OP_STENV: u32 = 14;
const OP_LDENV: u32 = 15;
const OP_SAVE: u32 = 16;
const OP_RSTOR: u32 = 17;

/// The operand kind and `st(i)`, and the address expression if in memory.
fn loc(l: &FLoc) -> (u32, Option<&Expr>) {
    match l {
        FLoc::St(i) => (u32::from(*i & 7) << 12, None),
        FLoc::F32(a) => (1 << 8, Some(a)),
        FLoc::F64(a) => (2 << 8, Some(a)),
        FLoc::F80(a) => (3 << 8, Some(a)),
        FLoc::I16(a) => (4 << 8, Some(a)),
        FLoc::I32(a) => (5 << 8, Some(a)),
        FLoc::I64(a) => (6 << 8, Some(a)),
    }
}

fn sub(n: u32) -> u32 {
    n << 16
}

fn encode(f: &Fpu) -> (u32, Option<&Expr>) {
    match f {
        Fpu::Load(l) => {
            let (k, a) = loc(l);
            (OP_LOAD | k, a)
        }
        Fpu::Const(c) => {
            let n = match c {
                FConst::One => 0,
                FConst::Zero => 1,
                FConst::Pi => 2,
                FConst::L2e => 3,
                FConst::L2t => 4,
                FConst::Lg2 => 5,
                FConst::Ln2 => 6,
            };
            (OP_CONST | sub(n), None)
        }
        Fpu::Store { dst, pop } => {
            let (k, a) = loc(dst);
            (OP_STORE | k | (u32::from(*pop) << 24), a)
        }
        Fpu::Arith { op, dst, src, pop } => {
            let n = match op {
                FArith::Add => 0,
                FArith::Mul => 1,
                FArith::Sub => 2,
                FArith::SubR => 3,
                FArith::Div => 4,
                FArith::DivR => 5,
            };
            let (k, a) = loc(src);
            (
                OP_ARITH | k | sub(n) | (u32::from(*dst & 7) << 20) | (u32::from(*pop) << 24),
                a,
            )
        }
        Fpu::Unary(u) => {
            let n = match u {
                FUnary::Chs => 0,
                FUnary::Abs => 1,
                FUnary::Sqrt => 2,
                FUnary::Sin => 3,
                FUnary::Cos => 4,
                FUnary::Rndint => 5,
                FUnary::F2xm1 => 6,
                FUnary::Tst => 7,
                FUnary::Xam => 8,
            };
            (OP_UNARY | sub(n), None)
        }
        Fpu::Binary(b) => {
            let n = match b {
                FBinary::Patan => 0,
                FBinary::Yl2x => 1,
                FBinary::Scale => 2,
                FBinary::Prem => 3,
                FBinary::Prem1 => 4,
                FBinary::Ptan => 5,
            };
            (OP_BINARY | sub(n), None)
        }
        Fpu::Compare { src, pops } => {
            let (k, a) = loc(src);
            (OP_COMPARE | k | (u32::from(*pops & 3) << 24), a)
        }
        Fpu::Xch(i) => (OP_XCH | (u32::from(*i & 7) << 12), None),
        Fpu::Free(i) => (OP_FREE | (u32::from(*i & 7) << 12), None),
        Fpu::IncStp => (OP_INCSTP, None),
        Fpu::DecStp => (OP_DECSTP, None),
        Fpu::Init => (OP_INIT, None),
        Fpu::Clex => (OP_CLEX, None),
        Fpu::Ldcw(v) => (OP_LDCW, Some(v)),
        Fpu::Stenv(a) => (OP_STENV, Some(a)),
        Fpu::Ldenv(a) => (OP_LDENV, Some(a)),
        Fpu::Save(a) => (OP_SAVE, Some(a)),
        Fpu::Rstor(a) => (OP_RSTOR, Some(a)),
    }
}

/// Condition bits of the status word.
const C0: i64 = 0x0100;
const C2: i64 = 0x0400;
const C3: i64 = 0x4000;

/// The parts of `rc_cpu` that only x87 code touches. Each is a region of its own to Cranelift:
/// no access to guest memory or to another part changes it, so that a value just stored is not
/// loaded again, and a `top` that the next operation moves on is not stored.
#[derive(Clone, Copy)]
enum Part {
    Stack,
    Top,
    Control,
    Status,
    Tag,
}

impl Emitter<'_, '_> {
    fn part(&mut self, part: Part) -> MemFlagsData {
        let region = self.b.func.dfg.alias_regions.insert(AliasRegionData {
            user_id: part as u32,
            description: "x87".into(),
        });
        MemFlagsData::trusted().with_alias_region(Some(region))
    }

    fn get(&mut self, part: Part, t: Type, at: i32) -> Value {
        let flags = self.part(part);
        self.b.ins().load(t, flags, self.c, at)
    }

    fn put(&mut self, part: Part, v: Value, at: i32) {
        let flags = self.part(part);
        self.b.ins().store(flags, v, self.c, at);
    }

    fn top(&mut self) -> Value {
        let top = self.get(Part::Top, types::I8, layout::FPU_TOP);
        self.b.ins().uextend(types::I32, top)
    }

    fn set_top(&mut self, top: Value) {
        let top = self.b.ins().ireduce(types::I8, top);
        self.put(Part::Top, top, layout::FPU_TOP);
    }

    /// The number of the register `i` after the one numbered `top`.
    fn after(&mut self, top: Value, i: i64) -> Value {
        if i == 0 {
            return top;
        }
        let n = self.b.ins().iadd_imm_s(top, i);
        self.b.ins().band_imm_u(n, 7)
    }

    /// Where the register numbered `n` is.
    fn register(&mut self, n: Value) -> Value {
        let n = self.b.ins().uextend(self.ptr, n);
        let at = self.b.ins().ishl_imm_u(n, 3);
        self.b.ins().iadd(self.c, at)
    }

    fn st(&mut self, top: Value, i: u8) -> Value {
        let n = self.after(top, i64::from(i & 7));
        let (at, flags) = (self.register(n), self.part(Part::Stack));
        self.b.ins().load(types::F64, flags, at, layout::FPU_STACK)
    }

    fn set_st(&mut self, top: Value, i: u8, v: Value) {
        let n = self.after(top, i64::from(i & 7));
        let (at, flags) = (self.register(n), self.part(Part::Stack));
        self.b.ins().store(flags, v, at, layout::FPU_STACK);
    }

    /// Marks the register numbered `n` as empty, or as in use.
    fn tag(&mut self, n: Value, empty: bool) {
        let tags = self.get(Part::Tag, types::I16, layout::FPU_TAG);
        let shift = self.b.ins().ishl_imm_u(n, 1);
        let three = self.b.ins().iconst(types::I32, 3);
        let bits = self.b.ins().ishl(three, shift);
        let bits = self.b.ins().ireduce(types::I16, bits);
        let tags = if empty {
            self.b.ins().bor(tags, bits)
        } else {
            self.b.ins().band_not(tags, bits)
        };
        self.put(Part::Tag, tags, layout::FPU_TAG);
    }

    fn push(&mut self, v: Value) {
        let top = self.top();
        let top = self.after(top, -1);
        self.set_top(top);
        self.set_st(top, 0, v);
        self.tag(top, false);
    }

    fn pop(&mut self, times: u8) {
        for _ in 0..times {
            let top = self.top();
            self.tag(top, true);
            let top = self.after(top, 1);
            self.set_top(top);
        }
    }

    /// An operand's value; none for a format that is left to the helper.
    fn operand(&mut self, l: &FLoc) -> Option<Value> {
        let (t, a) = match l {
            FLoc::St(i) => {
                let top = self.top();
                return Some(self.st(top, *i));
            }
            FLoc::F32(a) => (types::F32, a),
            FLoc::F64(a) => (types::F64, a),
            FLoc::I16(a) => (types::I16, a),
            FLoc::I32(a) => (types::I32, a),
            FLoc::I64(a) => (types::I64, a),
            FLoc::F80(_) => return None,
        };
        let at = self.address(a);
        let v = self.b.ins().load(t, Self::guest(), at, 0);
        Some(match t {
            types::F64 => v,
            types::F32 => self.b.ins().fpromote(types::F64, v),
            types::I16 => {
                let v = self.b.ins().sextend(types::I32, v);
                self.b.ins().fcvt_from_sint(types::F64, v)
            }
            _ => self.b.ins().fcvt_from_sint(types::F64, v),
        })
    }

    /// A result rounded to the precision the control word selects.
    fn rounded(&mut self, v: Value) -> Value {
        let control = self.get(Part::Control, types::I16, layout::FPU_CONTROL);
        let double = self.b.ins().band_imm_u(control, 0x300);
        let single = self.b.ins().fdemote(types::F32, v);
        let single = self.b.ins().fpromote(types::F64, single);
        self.b.ins().select(double, v, single)
    }

    /// Compares two values into the status word.
    fn compare(&mut self, a: Value, b: Value) {
        let status = self.get(Part::Status, types::I16, layout::FPU_STATUS);
        let mut status = self.b.ins().band_imm_u(status, 0xb8ff);
        for (cc, bit) in [
            (FloatCC::UnorderedOrLessThan, C0),
            (FloatCC::Unordered, C2),
            (FloatCC::UnorderedOrEqual, C3),
        ] {
            let is = self.b.ins().fcmp(cc, a, b);
            let is = self.b.ins().uextend(types::I16, is);
            let is = self.b.ins().ishl_imm_u(is, i64::from(bit.trailing_zeros()));
            status = self.b.ins().bor(status, is);
        }
        self.put(Part::Status, status, layout::FPU_STATUS);
    }

    /// The status word with the top of the stack in it.
    pub(super) fn fpu_status(&mut self) -> Value {
        let status = self.get(Part::Status, types::I16, layout::FPU_STATUS);
        let status = self.b.ins().band_imm_u(status, 0xc7ff);
        let top = self.get(Part::Top, types::I8, layout::FPU_TOP);
        let top = self.b.ins().uextend(types::I16, top);
        let top = self.b.ins().ishl_imm_u(top, 11);
        self.b.ins().bor(status, top)
    }

    pub(super) fn fpu_control(&mut self) -> Value {
        self.get(Part::Control, types::I16, layout::FPU_CONTROL)
    }

    /// One x87 operation.
    pub(super) fn fpu(&mut self, op: &Fpu) {
        if !self.fpu_inline(op) {
            self.fpu_helper(op);
        }
    }

    fn fpu_helper(&mut self, op: &Fpu) {
        let (code, arg) = encode(op);
        let arg = match arg {
            Some(e) => self.exact(e, W::B32),
            None => self.c32(0),
        };
        let code = self.c32(code);
        self.helper(helper::FPU, &[code, arg], false);
    }

    /// The operation as machine code; false, and nothing done, if it is left to the helper.
    fn fpu_inline(&mut self, op: &Fpu) -> bool {
        match op {
            Fpu::Load(l) => {
                let Some(v) = self.operand(l) else {
                    return false;
                };
                self.push(v);
            }
            Fpu::Const(c @ (FConst::One | FConst::Zero)) => {
                let one = matches!(c, FConst::One);
                let v = self.b.ins().f64const(f64::from(u8::from(one)));
                self.push(v);
            }
            Fpu::Store { dst, pop } => {
                match dst {
                    FLoc::St(i) => {
                        let top = self.top();
                        let v = self.st(top, 0);
                        self.set_st(top, *i, v);
                    }
                    FLoc::F32(a) | FLoc::F64(a) => {
                        let top = self.top();
                        let mut v = self.st(top, 0);
                        if matches!(dst, FLoc::F32(_)) {
                            v = self.b.ins().fdemote(types::F32, v);
                        }
                        let at = self.address(a);
                        self.b.ins().store(Self::guest(), v, at, 0);
                    }
                    FLoc::I32(a) => return self.store_integer(op, types::I32, a, *pop),
                    FLoc::I64(a) => return self.store_integer(op, types::I64, a, *pop),
                    FLoc::I16(_) | FLoc::F80(_) => return false,
                }
                self.pop(u8::from(*pop));
            }
            Fpu::Arith { op, dst, src, pop } => {
                let Some(b) = self.operand(src) else {
                    return false;
                };
                let top = self.top();
                let a = self.st(top, *dst);
                let r = match op {
                    FArith::Add => self.b.ins().fadd(a, b),
                    FArith::Mul => self.b.ins().fmul(a, b),
                    FArith::Sub => self.b.ins().fsub(a, b),
                    FArith::SubR => self.b.ins().fsub(b, a),
                    FArith::Div => self.b.ins().fdiv(a, b),
                    FArith::DivR => self.b.ins().fdiv(b, a),
                };
                let r = self.rounded(r);
                self.set_st(top, *dst, r);
                self.pop(u8::from(*pop));
            }
            Fpu::Unary(u @ (FUnary::Chs | FUnary::Abs | FUnary::Sqrt)) => {
                let top = self.top();
                let v = self.st(top, 0);
                let v = match u {
                    FUnary::Chs => self.b.ins().fneg(v),
                    FUnary::Abs => self.b.ins().fabs(v),
                    _ => {
                        let v = self.b.ins().sqrt(v);
                        self.rounded(v)
                    }
                };
                self.set_st(top, 0, v);
            }
            Fpu::Unary(FUnary::Tst) => {
                let top = self.top();
                let a = self.st(top, 0);
                let zero = self.b.ins().f64const(0.0);
                self.compare(a, zero);
            }
            Fpu::Compare { src, pops } => {
                let Some(b) = self.operand(src) else {
                    return false;
                };
                let top = self.top();
                let a = self.st(top, 0);
                self.compare(a, b);
                self.pop(*pops & 3);
            }
            Fpu::Xch(i) => {
                let top = self.top();
                let (a, b) = (self.st(top, 0), self.st(top, *i));
                self.set_st(top, 0, b);
                self.set_st(top, *i, a);
            }
            Fpu::Ldcw(v) => {
                let v = self.exact(v, W::B16);
                self.put(Part::Control, v, layout::FPU_CONTROL);
            }
            _ => return false,
        }
        true
    }

    /// `st(0)` as an integer: cut off at the point and well within the range, as C's conversions
    /// ask for it, as machine code; the other roundings and what may not fit by the helper.
    fn store_integer(&mut self, op: &Fpu, t: Type, a: &Expr, pop: bool) -> bool {
        let [cut, other, join] = std::array::from_fn(|_| self.b.create_block());
        let control = self.get(Part::Control, types::I16, layout::FPU_CONTROL);
        let mode = self.b.ins().band_imm_u(control, 0xc00);
        let cuts = self.b.ins().icmp_imm_u(IntCC::Equal, mode, 0xc00);
        let top = self.top();
        let v = self.st(top, 0);
        let size = self.b.ins().fabs(v);
        let most = if t == types::I32 { 31 } else { 62 };
        let most = self.b.ins().f64const(f64::from(2.0f32.powi(most)));
        // Not so for a NaN.
        let fits = self.b.ins().fcmp(FloatCC::LessThan, size, most);
        let both = self.b.ins().band(cuts, fits);
        self.b.ins().brif(both, cut, &[], other, &[]);
        self.b.switch_to_block(cut);
        let v = self.b.ins().fcvt_to_sint_sat(t, v);
        let at = self.address(a);
        self.b.ins().store(Self::guest(), v, at, 0);
        self.pop(u8::from(pop));
        self.b.ins().jump(join, &[]);
        self.b.switch_to_block(other);
        self.fpu_helper(op);
        self.b.ins().jump(join, &[]);
        self.b.switch_to_block(join);
        true
    }
}
