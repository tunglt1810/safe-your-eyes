use sye_e2e::SyeTestEnv;

#[test]
fn test_t2_cli_04_invalid_disable_argument() {
    let env = SyeTestEnv::new("test_t2_cli_04_invalid_disable_argument");
    for bad_arg in ["notanumber", "-5"] {
        let res = env.run_cli(&["--disable", bad_arg], Some(&env.default_socket), None);
        assert_ne!(
            res.exit_code(),
            0,
            "--disable {bad_arg} should exit non-zero"
        );
        assert!(
            !res.stderr.trim().is_empty(),
            "--disable {bad_arg} should write stderr"
        );
    }
}

#[test]
fn test_t2_cfg_04_pre_break_warning_ge_short_interval_rejected() {
    let env = SyeTestEnv::new("test_t2_cfg_04_pre_break_warning_ge_short_interval_rejected");
    let cfg = env.write_profile_config_named(
        "short_break_interval_secs = 5\npre_break_warning_secs = 10\n",
        "bad_prebreak.toml",
        true,
    );
    let res = env.run_cli(&["--validate-config"], None, Some(&cfg));
    assert_eq!(
        res.exit_code(),
        1,
        "pre_break >= short_interval should exit 1, got {:?}",
        res.code
    );
    assert!(!res.stderr.trim().is_empty());
}
