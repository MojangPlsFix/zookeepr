//! The app's add-project routing (AC-PROJ-32, M2.P7; D32, D37): a WSL UNC path is added in its distro's
//! environment with the Linux path, never by the native core; other Windows paths stay native and unchanged.
//! The end-to-end leg (palette add of a `\\wsl.localhost\…` path, native `git.exe` shim silent) is manual.

use zookeepr_app::wsl::project_target;

#[test]
fn wsl_unc_paths_route_to_distro() {
    let cases = [
        (
            r"\\wsl.localhost\Ubuntu\home\u\src\app",
            "wsl:Ubuntu",
            "/home/u/src/app",
        ),
        (r"\\wsl$\Ubuntu-22.04\home\u", "wsl:Ubuntu-22.04", "/home/u"),
        (r"\\?\UNC\wsl.localhost\Ubuntu\srv\x", "wsl:Ubuntu", "/srv/x"),
        (r"C:\src\app", "native", r"C:\src\app"),
        (r"\\fileserver\share\app", "native", r"\\fileserver\share\app"),
    ];
    for selected in ["native", "wsl:Debian"] {
        for (path, env, routed) in cases {
            assert_eq!(
                project_target(path, selected),
                (env.to_owned(), routed.to_owned()),
                "{path} with {selected} selected"
            );
        }
    }
}
