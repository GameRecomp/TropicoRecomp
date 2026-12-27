// SPDX-License-Identifier: MIT
//! The frequent x87 operations as WebAssembly code on the registers in `rc_cpu`, the same ones
//! as in rc-emit-native's `fpu.rs` and with the same results. The others go to `rc.fpu`.

use rc_ir::{Expr, FArith, FConst, FLoc, FUnary, Fpu, W};
use wasm_encoder::{BlockType, ValType};

use super::{Emitter, L_C, guest, layout, mem};

/// Condition bits of the status word.
const C0: i32 = 0x0100;
const C2: i32 = 0x0400;
const C3: i32 = 0x4000;

impl Emitter<'_> {
    fn double(&mut self) -> u32 {
        (self.free_double.pop()).unwrap_or_else(|| self.new_local(ValType::F64))
    }

    /// `top` into a new scratch local.
    fn top(&mut self) -> u32 {
        let top = self.scratch(W::B32);
        self.i()
            .local_get(L_C)
            .i32_load8_u(mem(layout::FPU_TOP, 0))
            .local_set(top);
        top
    }

    /// The host address of `st(i)`, before the offset of the registers.
    fn register(&mut self, top: u32, i: u8) {
        self.i().local_get(top);
        if i & 7 != 0 {
            self.i()
                .i32_const(i32::from(i & 7))
                .i32_add()
                .i32_const(7)
                .i32_and();
        }
        self.i().i32_const(3).i32_shl().local_get(L_C).i32_add();
    }

    fn st(&mut self, top: u32, i: u8) {
        self.register(top, i);
        self.i().f64_load(mem(layout::FPU_STACK, 3));
    }

    fn set_st(&mut self, top: u32, i: u8, v: u32) {
        self.register(top, i);
        self.i().local_get(v).f64_store(mem(layout::FPU_STACK, 3));
    }

    /// Marks the register whose number is in `n` as empty, or as in use.
    fn tag(&mut self, n: u32, empty: bool) {
        self.i()
            .local_get(L_C)
            .local_get(L_C)
            .i32_load16_u(mem(layout::FPU_TAG, 1));
        self.i()
            .i32_const(3)
            .local_get(n)
            .i32_const(1)
            .i32_shl()
            .i32_shl();
        if empty {
            self.i().i32_or();
        } else {
            self.i().i32_const(-1).i32_xor().i32_and();
        }
        self.i().i32_store16(mem(layout::FPU_TAG, 1));
    }

    /// Moves `top`, also in the local it is in.
    fn turn(&mut self, top: u32, by: i32) {
        self.i()
            .local_get(L_C)
            .local_get(top)
            .i32_const(by)
            .i32_add()
            .i32_const(7)
            .i32_and()
            .local_tee(top)
            .i32_store8(mem(layout::FPU_TOP, 0));
    }

    /// Pushes the value in the local `v`.
    fn push(&mut self, v: u32) {
        let top = self.top();
        self.turn(top, -1);
        self.set_st(top, 0, v);
        self.tag(top, false);
        self.release(top, W::B32);
    }

    fn pop(&mut self, top: u32, times: u8) {
        for _ in 0..times {
            self.tag(top, true);
            self.turn(top, 1);
        }
    }

    /// An operand's value on the stack; false for a format that is left to the helper.
    fn operand(&mut self, l: &FLoc) -> bool {
        let a = match l {
            FLoc::St(i) => {
                let top = self.top();
                self.st(top, *i);
                self.release(top, W::B32);
                return true;
            }
            FLoc::F80(_) => return false,
            FLoc::F32(a) | FLoc::F64(a) | FLoc::I16(a) | FLoc::I32(a) | FLoc::I64(a) => a,
        };
        self.address(a);
        match l {
            FLoc::F32(_) => self.i().f32_load(guest()).f64_promote_f32(),
            FLoc::I16(_) => self.i().i32_load16_s(guest()).f64_convert_i32_s(),
            FLoc::I32(_) => self.i().i32_load(guest()).f64_convert_i32_s(),
            FLoc::I64(_) => self.i().i64_load(guest()).f64_convert_i64_s(),
            _ => self.i().f64_load(guest()),
        };
        true
    }

    /// The control word's bits in `mask`.
    fn control(&mut self, mask: i32) {
        self.i()
            .local_get(L_C)
            .i32_load16_u(mem(layout::FPU_CONTROL, 1))
            .i32_const(mask)
            .i32_and();
    }

    /// The result in `v`, rounded to the precision the control word selects.
    fn rounded(&mut self, v: u32) {
        self.control(0x300);
        self.i()
            .i32_eqz()
            .if_(BlockType::Empty)
            .local_get(v)
            .f32_demote_f64()
            .f64_promote_f32()
            .local_set(v)
            .end();
    }

    /// Compares `st(0)` with the value in `b` into the status word.
    fn compare(&mut self, top: u32, b: u32) {
        let a = self.double();
        self.st(top, 0);
        self.i().local_set(a);
        self.i()
            .local_get(L_C)
            .local_get(L_C)
            .i32_load16_u(mem(layout::FPU_STATUS, 1))
            .i32_const(!(C0 | C2 | C3 | 0x0200))
            .i32_and();
        // Less, equal, or neither of them nor greater: then all three.
        self.i()
            .i32_const(C0)
            .i32_const(C3)
            .i32_const(0)
            .i32_const(C0 | C2 | C3)
            .local_get(a)
            .local_get(b)
            .f64_gt()
            .select();
        self.i().local_get(a).local_get(b).f64_eq().select();
        self.i().local_get(a).local_get(b).f64_lt().select();
        self.i().i32_or().i32_store16(mem(layout::FPU_STATUS, 1));
        self.free_double.push(a);
    }

    /// The status word with the top of the stack in it.
    pub(super) fn fpu_status(&mut self) {
        self.i()
            .local_get(L_C)
            .i32_load16_u(mem(layout::FPU_STATUS, 1))
            .i32_const(0xc7ff)
            .i32_and()
            .local_get(L_C)
            .i32_load8_u(mem(layout::FPU_TOP, 0))
            .i32_const(11)
            .i32_shl()
            .i32_or();
    }

    /// The operation as WebAssembly; false, and nothing done, if it is left to the helper.
    pub(super) fn fpu(&mut self, op: &Fpu) -> bool {
        let v = self.double();
        let done = self.fpu_with(op, v);
        self.free_double.push(v);
        done
    }

    fn fpu_with(&mut self, op: &Fpu, v: u32) -> bool {
        match op {
            Fpu::Load(l) => {
                if !self.operand(l) {
                    return false;
                }
                self.i().local_set(v);
                self.push(v);
            }
            Fpu::Const(c @ (FConst::One | FConst::Zero)) => {
                let one = matches!(c, FConst::One);
                self.i().f64_const(f64::from(u8::from(one)).into());
                self.i().local_set(v);
                self.push(v);
            }
            Fpu::Store { dst, pop } => {
                let top = match dst {
                    FLoc::St(i) => {
                        let top = self.top();
                        self.st(top, 0);
                        self.i().local_set(v);
                        self.set_st(top, *i, v);
                        top
                    }
                    FLoc::F32(a) => {
                        let top = self.top();
                        self.address(a);
                        self.st(top, 0);
                        self.i().f32_demote_f64().f32_store(guest());
                        top
                    }
                    FLoc::F64(a) => {
                        let top = self.top();
                        self.address(a);
                        self.st(top, 0);
                        self.i().f64_store(guest());
                        top
                    }
                    FLoc::I32(a) => return self.store_integer(op, false, a, *pop, v),
                    FLoc::I64(a) => return self.store_integer(op, true, a, *pop, v),
                    FLoc::I16(_) | FLoc::F80(_) => return false,
                };
                self.pop(top, u8::from(*pop));
                self.release(top, W::B32);
            }
            Fpu::Arith { op, dst, src, pop } => {
                if !self.operand(src) {
                    return false;
                }
                self.i().local_set(v);
                let top = self.top();
                let reversed = matches!(op, FArith::SubR | FArith::DivR);
                if reversed {
                    self.i().local_get(v);
                }
                self.st(top, *dst);
                if !reversed {
                    self.i().local_get(v);
                }
                match op {
                    FArith::Add => self.i().f64_add(),
                    FArith::Mul => self.i().f64_mul(),
                    FArith::Sub | FArith::SubR => self.i().f64_sub(),
                    FArith::Div | FArith::DivR => self.i().f64_div(),
                };
                self.i().local_set(v);
                self.rounded(v);
                self.set_st(top, *dst, v);
                self.pop(top, u8::from(*pop));
                self.release(top, W::B32);
            }
            Fpu::Unary(u @ (FUnary::Chs | FUnary::Abs | FUnary::Sqrt)) => {
                let top = self.top();
                self.st(top, 0);
                match u {
                    FUnary::Chs => self.i().f64_neg(),
                    FUnary::Abs => self.i().f64_abs(),
                    _ => self.i().f64_sqrt(),
                };
                self.i().local_set(v);
                if matches!(u, FUnary::Sqrt) {
                    self.rounded(v);
                }
                self.set_st(top, 0, v);
                self.release(top, W::B32);
            }
            Fpu::Unary(FUnary::Tst) => {
                let top = self.top();
                self.i().f64_const(0.0.into()).local_set(v);
                self.compare(top, v);
                self.release(top, W::B32);
            }
            Fpu::Compare { src, pops } => {
                if !self.operand(src) {
                    return false;
                }
                self.i().local_set(v);
                let top = self.top();
                self.compare(top, v);
                self.pop(top, *pops & 3);
                self.release(top, W::B32);
            }
            Fpu::Xch(i) => {
                let (top, other) = (self.top(), self.double());
                self.st(top, 0);
                self.i().local_set(v);
                self.st(top, *i);
                self.i().local_set(other);
                self.set_st(top, 0, other);
                self.set_st(top, *i, v);
                self.free_double.push(other);
                self.release(top, W::B32);
            }
            Fpu::Ldcw(word) => {
                self.i().local_get(L_C);
                self.exact(word, W::B16);
                self.i().i32_store16(mem(layout::FPU_CONTROL, 1));
            }
            _ => return false,
        }
        true
    }

    /// `st(0)` as an integer: cut off at the point and well within the range, as C's conversions
    /// ask for it, here; the other roundings and what may not fit by the helper.
    fn store_integer(&mut self, op: &Fpu, wide: bool, a: &Expr, pop: bool, v: u32) -> bool {
        let top = self.top();
        self.st(top, 0);
        self.i().local_set(v);
        self.control(0xc00);
        self.i().i32_const(0xc00).i32_eq();
        let most = 2.0f64.powi(if wide { 62 } else { 31 });
        // Not so for a NaN.
        self.i()
            .local_get(v)
            .f64_abs()
            .f64_const(most.into())
            .f64_lt()
            .i32_and()
            .if_(BlockType::Empty);
        self.address(a);
        self.i().local_get(v);
        if wide {
            self.i().i64_trunc_sat_f64_s().i64_store(guest());
        } else {
            self.i().i32_trunc_sat_f64_s().i32_store(guest());
        }
        self.pop(top, u8::from(pop));
        self.i().else_();
        self.fpu_helper(op);
        self.i().end();
        self.release(top, W::B32);
        true
    }
}
