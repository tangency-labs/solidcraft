//! The memos the application names for its kernels: its own test binary, with this one test. The
//! kernels are the process's, and a test beside it could hold the one that ran before the memos
//! were named.

use std::sync::Arc;

use solidcore::Kernel;
use solidcore_ops::session;

/// tangency-labs/solidcraft#41979: a kernel that ran a call before the application named the
/// memos its kernels share shares them afterwards too, so what another kernel proved is not
/// proved again on it. The calls run one after another, each on the kernel given back last.
#[test]
fn a_kernel_from_before_the_memos_were_named_shares_them() {
    let certificates = || {
        session::run("certificates", |k| {
            Ok(solidcore_ops::Result::Ok(Arc::clone(&k.certificates)))
        })
        .unwrap()
        .unwrap()
    };
    let before = certificates();
    let memos = session::SharedMemos::default();
    let mut other = Kernel::default();
    other.share_memos(&memos);
    assert!(!Arc::ptr_eq(&before, &other.certificates));
    session::set_shared_memos(memos);
    for _ in 0..3 {
        assert!(Arc::ptr_eq(&certificates(), &other.certificates));
    }
}
