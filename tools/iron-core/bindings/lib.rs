const ERROR: i64 = i64::MIN;
#[cfg(target_arch = "wasm32")]
static mut BUFFER: [i32; 1024] = [0; 1024];
#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub extern "C" fn buffer() -> *mut i32 {
    std::ptr::addr_of_mut!(BUFFER).cast()
}

/// # Safety
/// Caller supplies len initialized, aligned i32 values for this call.
#[no_mangle]
pub unsafe extern "C" fn iron_solve(ptr: *const i32, len: usize) -> i64 {
    if len > 1024 || ptr.is_null() {
        return ERROR;
    }
    let input = std::slice::from_raw_parts(ptr, len);
    solve(input).map(i64::from).unwrap_or(ERROR)
}

#[cfg(iron_cli)]
fn main() {
    let input: Result<Vec<i32>, _> = std::env::args().skip(1).take(1025).map(|x| x.parse()).collect();
    match input.ok().filter(|x| x.len() <= 1024).and_then(|x| solve(&x)) {
        Some(n) => println!("{}", n),
        None => { eprintln!("invalid"); std::process::exit(2); }
    }
}
