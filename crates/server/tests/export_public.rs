//! The public sync export (#275): tools/test-export-public.sh runs
//! tools/export-public.sh against a fake dev repo and a fake public repo.

use std::path::Path;
use std::process::Command;

#[test]
// Windows starts System32's WSL `bash` whatever PATH says; the Linux CI job runs this check (#256).
#[cfg_attr(windows, ignore = "needs a Unix bash; checked on Linux")]
fn export_public_snapshot() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("bash")
        .arg(root.join("tools/test-export-public.sh"))
        .output()
        .expect("run tools/test-export-public.sh");
    assert!(
        out.status.success(),
        "tools/test-export-public.sh failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
