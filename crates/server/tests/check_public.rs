//! The open-source check (#253): tools/check-public.sh must find no personal
//! string (a machine or user name, a home path, a hostname) in the tree.

use std::path::Path;
use std::process::Command;

#[test]
// Windows starts System32's WSL `bash` whatever PATH says; the Linux CI job runs this check (#256).
#[cfg_attr(windows, ignore = "needs a Unix bash; checked on Linux")]
fn tree_has_no_personal_strings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("bash")
        .arg(root.join("tools/check-public.sh"))
        .arg(&root)
        .output()
        .expect("run tools/check-public.sh");
    assert!(
        out.status.success(),
        "tools/check-public.sh failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
