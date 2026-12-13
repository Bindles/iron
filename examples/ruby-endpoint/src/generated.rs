// Generated from positive_total.rb by tools/iron-core/generate.mjs
#![allow(unused_parens, unused_mut, clippy::all)]
#[rustfmt::skip]
pub fn solve(v_nums: &[i32]) -> Option<i32> {
  let mut v_total = (0i32);
  for &v_n in v_nums {
    if (v_n > (0i32)) {
      v_total = (v_total).checked_add(v_n)?;
    }
  }
  Some(v_total)
}
