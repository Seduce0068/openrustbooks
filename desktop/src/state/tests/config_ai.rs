use super::*;

#[test]
fn config_round_trip_in_memory() {
    let state = AppState::new(AppConfig::default());
    assert!(!state.is_ai_enabled(), "AI must be off by default");
    let mut config = state.config();
    config.ai.enabled = true;
    state.update_config(config).unwrap();
    assert!(state.is_ai_enabled());
    assert!(state.config().ai.enabled);
}

/// lint_config は現在の lint 設定を clone で返し、変更は state へ漏れないこと。
#[test]
fn lint_config_returns_current_settings_as_clone() {
    let state = AppState::new(AppConfig::default());
    let expected = state.config().lint;
    assert!(expected.enabled);
    assert!(expected.disable_rules.iter().any(|r| r == "MD013"));
    assert!(!expected.warnings_as_errors);

    let mut config = state.config();
    config.lint.warnings_as_errors = true;
    config.lint.enable_rules.push("MD001".to_string());
    state.update_config(config).unwrap();

    let actual = state.lint_config();
    assert!(actual.warnings_as_errors);
    assert_eq!(actual.enable_rules, vec!["MD001".to_string()]);
    // 返り値を書き換えても state の設定は不変（clone であることの確認）。
    let mut mutated = actual;
    mutated.warnings_as_errors = false;
    assert!(state.lint_config().warnings_as_errors);
}

#[test]
fn save_config_writes_current_config() {
    let _test_lock = lock_config_file_blocking();
    let _guard = ConfigFileGuard::new();
    let state = AppState::new(AppConfig::default());
    let mut config = state.config();
    config.general.theme = "solarized".to_string();
    state.update_config(config).unwrap();

    state.save_config().unwrap();

    let bytes = saved_config_toml().expect("save_config が config.toml を書くこと");
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("solarized"));
}

#[test]
fn ai_service_is_none_before_enabling() {
    let state = AppState::new(AppConfig::default());
    assert!(!state.is_ai_enabled());
    assert!(state.ai_service().is_none());
}

#[test]
fn ai_service_is_none_when_update_config_disables_ai() {
    let state = AppState::new(AppConfig::default());
    let mut config = state.config();
    config.ai.enabled = true;
    state.update_config(config).unwrap();
    assert!(state.is_ai_enabled());

    // service が未生成でも、無効設定ならガードが None を返すことを確認。
    let mut config = state.config();
    config.ai.enabled = false;
    state.update_config(config).unwrap();
    assert!(!state.is_ai_enabled());
    assert!(state.ai_service().is_none());
}

#[test]
fn disable_ai_service_clears_service() {
    let state = AppState::new(AppConfig::default());
    state.disable_ai_service();
    assert!(state.ai_service().is_none());
}

#[tokio::test]
async fn refresh_ai_service_disabled_keeps_service_none() {
    let state = AppState::new(AppConfig::default());
    state.refresh_ai_service().await.unwrap();
    assert!(state.ai_service().is_none());
}

#[tokio::test]
async fn refresh_ai_service_propagates_init_error_and_keeps_service_none() {
    let state = AppState::new(AppConfig::default());
    let mut config = state.config();
    config.ai.enabled = true;
    config.ai.default_provider = "unknown".to_string(); // create_client が即エラー
    state.update_config(config).unwrap();

    // 生成失敗は呼び出し側へ伝播し、service は None のまま（fail-closed）。
    assert!(state.refresh_ai_service().await.is_err());
    assert!(state.ai_service().is_none());
}

/// prepare 完了直後に commit_config が入っても、古い service で上書きしない
/// こと（R2-BV01 の競合修正）。フックにより外部 AI API なしで再現する。
#[tokio::test]
async fn refresh_ai_service_discards_stale_service_when_config_is_committed_during_prepare() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = Arc::new(AppState::new(AppConfig::default()));

    let (_, old_service) = commit_enabled_service(&state, "dark").await;
    assert!(Arc::ptr_eq(&state.ai_service().unwrap(), &old_service));

    // refresh が読むのは revision 1 の config。その prepare 完了直後に
    // revision 2 をコミットするフックを仕込む（await 中の割込み相当）。
    let (mut replacement_config, commit_expected) = state.config_with_revision();
    replacement_config.general.theme = "light".to_string();
    let replacement_service = state
        .prepare_ai_service(&replacement_config)
        .await
        .unwrap()
        .expect("置換用 service が生成される");
    let state_for_hook = state.clone();
    let config_for_hook = replacement_config.clone();
    let service_for_hook = replacement_service.clone();
    state.set_after_prepare_hook(move || {
        state_for_hook
            .commit_config(
                commit_expected,
                config_for_hook.clone(),
                Some(service_for_hook.clone()),
            )
            .unwrap();
    });

    // 古い config から生成した service を持っていても、競合を検出して
    // commit 側の config / service を守る。
    state.refresh_ai_service().await.unwrap();

    assert_eq!(state.config_with_revision().1, 2);
    assert_config_eq(&state.config(), &replacement_config);
    let current = state
        .ai_service()
        .expect("競合後も有効設定の service が残る");
    assert!(Arc::ptr_eq(&current, &replacement_service));
    assert!(!Arc::ptr_eq(&current, &old_service));
}

/// 生成失敗時も、await 中に commit_config が成功していればその service を
/// 守ること（fail-closed 契約と競合安全性の両立）。
#[tokio::test]
async fn refresh_ai_service_keeps_committed_service_when_prepare_fails_after_commit() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = Arc::new(AppState::new(AppConfig::default()));

    commit_enabled_service(&state, "dark").await;

    // revision 2: 生成失敗する provider をコミット（service は None）。
    let (mut failing, expected) = state.config_with_revision();
    failing.ai.default_provider = "unknown".to_string();
    state.commit_config(expected, failing, None).unwrap();
    assert!(state.is_ai_enabled());
    assert!(state.ai_service().is_none());

    // revision 3: prepare 失敗後に別の commit_config が成功した状況を作る。
    let (mut replacement_config, commit_expected) = state.config_with_revision();
    replacement_config.ai.default_provider = "ollama".to_string();
    let replacement_service = state
        .prepare_ai_service(&replacement_config)
        .await
        .unwrap()
        .expect("置換用 service が生成される");
    let state_for_hook = state.clone();
    let config_for_hook = replacement_config.clone();
    let service_for_hook = replacement_service.clone();
    state.set_after_prepare_hook(move || {
        state_for_hook
            .commit_config(
                commit_expected,
                config_for_hook.clone(),
                Some(service_for_hook.clone()),
            )
            .unwrap();
    });

    // 生成失敗は Err で伝播するが、commit 済み service は破壊しない。
    assert!(state.refresh_ai_service().await.is_err());
    assert_eq!(state.config_with_revision().1, 3);
    assert_config_eq(&state.config(), &replacement_config);
    let current = state
        .ai_service()
        .expect("競合後も commit 済み service が残る");
    assert!(Arc::ptr_eq(&current, &replacement_service));
}

/// revision が変わらなければ生成した service で置換される（通常系の維持）。
#[tokio::test]
async fn refresh_ai_service_replaces_service_when_revision_is_unchanged() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = AppState::new(AppConfig::default());

    let (_, old_service) = commit_enabled_service(&state, "dark").await;

    state.refresh_ai_service().await.unwrap();

    let current = state.ai_service().expect("有効設定なら service がある");
    assert!(!Arc::ptr_eq(&current, &old_service));
    assert_eq!(state.config_with_revision().1, 1);
}

#[tokio::test]
async fn prepare_ai_service_failure_keeps_config_and_service_unchanged() {
    let state = AppState::new(AppConfig::default());
    let mut valid = AppConfig::default();
    valid.ai.enabled = true;
    valid.ai.default_provider = "ollama".to_string(); // 初期化時に HTTP 要求なし
    state.update_config(valid.clone()).unwrap();
    state.init_ai_service().await.unwrap();
    let before = state.ai_service();
    assert!(before.is_some());

    let mut invalid = valid.clone();
    invalid.ai.default_provider = "unknown".to_string();

    // 生成失敗は Err のみ。コミット（＝保存）に進まないため disk も不変。
    assert!(state.prepare_ai_service(&invalid).await.is_err());

    assert_config_eq(&state.config(), &valid);
    let after = state.ai_service();
    assert!(after.is_some());
    // 古い service は廃棄も復活もされず、同じ Arc が残る。
    assert!(Arc::ptr_eq(
        before.as_ref().unwrap(),
        after.as_ref().unwrap()
    ));
}

#[tokio::test]
async fn prepare_ai_service_disabled_returns_none() {
    let state = AppState::new(AppConfig::default());
    assert!(
        state
            .prepare_ai_service(&AppConfig::default())
            .await
            .unwrap()
            .is_none()
    );
    assert!(state.ai_service().is_none());
}

#[test]
fn normal_state_is_not_in_load_failure_mode() {
    let state = AppState::new(AppConfig::default());
    assert!(!state.config_load_failed());
}

/// 読み込み失敗状態では `commit_config` が保存前に拒否され、
/// メモリ・ディスク・revision のいずれも変化しないこと（R2-ER01）。
#[tokio::test]
async fn commit_config_rejected_when_config_load_failed() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = AppState::new_with_load_failure(AppConfig::default());
    assert!(state.config_load_failed());

    let (_, expected) = state.config_with_revision();
    let disk_before = saved_config_toml();
    let mut candidate = AppConfig::default();
    candidate.general.theme = "dark".to_string();

    let error = state
        .commit_config(expected, candidate, None)
        .expect_err("読み込み失敗状態では保存が拒否されること");
    match &error {
        CoreError::Storage(message) => {
            assert_eq!(message, CONFIG_LOAD_FAILED_MESSAGE);
        }
        other => panic!("expected Storage, got {other:?}"),
    }
    // 固定文言のみで、設定値やパスを含めないこと。
    assert!(!error.to_string().contains("config.toml"));
    assert!(!error.to_string().contains("dark"));

    assert_config_eq(&state.config(), &AppConfig::default());
    assert_eq!(state.config_with_revision().1, 0);
    assert_eq!(saved_config_toml(), disk_before, "ディスクは不変");
    assert!(state.ai_service().is_none());
}

#[tokio::test]
async fn commit_config_success_replaces_config_and_service_and_advances_revision() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = AppState::new(AppConfig::default());
    assert!(state.ai_service().is_none());
    let (_, expected) = state.config_with_revision();
    assert_eq!(expected, 0);

    let mut candidate = AppConfig::default();
    candidate.ai.enabled = true;
    candidate.ai.default_provider = "ollama".to_string();
    candidate.general.theme = "dark".to_string();
    let prepared = state.prepare_ai_service(&candidate).await.unwrap();
    assert!(prepared.is_some());

    state
        .commit_config(expected, candidate.clone(), prepared.clone())
        .unwrap();

    assert_config_eq(&state.config(), &candidate);
    assert_eq!(
        state.config_with_revision().1,
        1,
        "成功時のみ revision が進む"
    );
    let committed = state.ai_service().unwrap();
    assert!(Arc::ptr_eq(prepared.as_ref().unwrap(), &committed));

    // 無効設定をコミットすると service は None に置換される。
    let (_, expected) = state.config_with_revision();
    let disabled = AppConfig::default();
    let none_service = state.prepare_ai_service(&disabled).await.unwrap();
    assert!(none_service.is_none());
    state
        .commit_config(expected, disabled.clone(), none_service)
        .unwrap();
    assert_config_eq(&state.config(), &disabled);
    assert_eq!(state.config_with_revision().1, 2);
    assert!(state.ai_service().is_none());
}

#[tokio::test]
async fn commit_config_stale_expected_conflicts_and_keeps_everything() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = AppState::new(AppConfig::default());
    let (_, expected) = state.config_with_revision();

    let mut accepted = AppConfig::default();
    accepted.ai.enabled = true;
    accepted.ai.default_provider = "ollama".to_string();
    accepted.general.theme = "dark".to_string();
    let prepared = state.prepare_ai_service(&accepted).await.unwrap();
    state
        .commit_config(expected, accepted.clone(), prepared.clone())
        .unwrap();
    let service_before = state.ai_service().unwrap();
    let disk_before = saved_config_toml();
    assert!(disk_before.is_some());

    // 読み取ったままの古い expected で別設定をコミットしようとする。
    let mut stale = accepted.clone();
    stale.general.theme = "light".to_string();
    let err = state.commit_config(expected, stale, None).unwrap_err();
    match &err {
        CoreError::Conflict(message) => {
            assert_eq!(message, "Configuration changed since it was read");
        }
        other => panic!("expected Conflict, got {other:?}"),
    }
    assert!(
        err.to_string().starts_with("Configuration conflict:"),
        "Conflict の表示は固定文言のみ（設定値を含まない）"
    );

    assert_config_eq(&state.config(), &accepted);
    assert_eq!(
        state.config_with_revision().1,
        1,
        "Conflict で revision は不変"
    );
    assert_eq!(
        saved_config_toml(),
        disk_before,
        "Conflict でディスクは不変"
    );
    let service_after = state.ai_service().unwrap();
    assert!(
        Arc::ptr_eq(&service_before, &service_after),
        "Conflict で service は不変"
    );
}

#[tokio::test]
async fn two_commits_with_same_expected_only_one_succeeds() {
    let _test_lock = CONFIG_FILE_TEST_LOCK.lock().await;
    let _guard = ConfigFileGuard::new();
    let state = Arc::new(AppState::new(AppConfig::default()));
    let (_, expected) = state.config_with_revision();

    async fn commit(state: Arc<AppState>, expected: u64, theme: &'static str) -> CoreResult<()> {
        let mut candidate = AppConfig::default();
        candidate.general.theme = theme.to_string();
        // 両者が同じ expected を保持したまま await を跨ぐ状況を明示する。
        tokio::task::yield_now().await;
        state.commit_config(expected, candidate, None)
    }

    let (first, second) = tokio::join!(
        commit(state.clone(), expected, "dark"),
        commit(state.clone(), expected, "light"),
    );

    let conflicts = [&first, &second]
        .iter()
        .filter(|result| matches!(result, Err(CoreError::Conflict(_))))
        .count();
    assert_eq!(first.is_ok() as usize + second.is_ok() as usize, 1);
    assert_eq!(conflicts, 1, "古い expected の片方は必ず Conflict");
    assert_eq!(state.config_with_revision().1, 1);
    let winner = if first.is_ok() { "dark" } else { "light" };
    assert_eq!(state.config().general.theme, winner);
}
