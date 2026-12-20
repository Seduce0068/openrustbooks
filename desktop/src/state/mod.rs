//! Application state management.

use openrustbooks_core::{
    AppConfig, CoreError, CoreResult, LintConfig,
    ai_markdown::AiMarkdownService,
    document::{Document, DocumentId},
};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// ロックが poison 状態でもパニックさせず内部ガードを回収する。
fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

/// ロックが poison 状態でもパニックさせず内部ガードを回収する。
fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

/// 起動時の config.toml 読み込み失敗時に保存を拒否する固定文言。
///
/// 設定値・パス・生エラー文字列は一切含めない（R2-ER01 / fail-closed）。
pub const CONFIG_LOAD_FAILED_MESSAGE: &str = "Configuration load failed; saving is disabled";

/// 未保存文書を non-force で閉じようとした場合の固定文言。
///
/// 文書 id / path は一切含めない。IPC へは `ipc_error` が固定 code 経由で
/// 変換するため、この文言自体は内部エラーとしてのみ使う（ADR-0287）。
pub const DOCUMENT_UNSAVED_MESSAGE: &str = "Document has unsaved changes";

/// 保存開始後に本文が変更された場合の固定文言。
///
/// 文書 id / path / 本文は一切含めない。IPC へは `ipc_error` が固定 code
/// 経由で変換するため、この文言自体は内部エラーとしてのみ使う。
pub const DOCUMENT_SAVE_CONFLICT_MESSAGE: &str = "Document changed since it was read";

/// 編集対象の文書が存在しない場合の固定文言。
///
/// 文書 id / path は一切含めない（IPC へは `ipc_error` が固定 code 経由で
/// 変換するため、この文言自体は内部エラーとしてのみ使う）。
pub const DOCUMENT_NOT_FOUND_MESSAGE: &str = "Document not found";

/// 設定とその revision を同じロックで保持する（CAS の比較単位）。
struct ConfigState {
    config: AppConfig,
    revision: u64,
    /// 保存中のコミットがあるか。write guard を保存の外で解放するため、
    /// 同一 expected の二重通過を防ぐ予約フラグとして使う。
    pending: bool,
    /// 起動時に config.toml を読み込めなかったか。true の間は保存を拒否する。
    config_load_failed: bool,
}

/// Application state shared across commands
pub struct AppState {
    config: RwLock<ConfigState>,
    /// Android の Tauri `app.path().app_data_dir()` などで注入されたデータディレクトリ。
    data_dir: Option<std::path::PathBuf>,
    documents: RwLock<HashMap<DocumentId, Document>>,
    ai_service: RwLock<Option<Arc<AiMarkdownService>>>,
    unsaved_changes: RwLock<HashMap<DocumentId, bool>>,
    /// 文書 id 単位の世代カウンタ。本文を更新するたびに前進し、保存 CAS の
    /// 比較単位として使う。`documents` と同じ順（documents -> generations）
    /// でロックを取得すること。文書を閉じても削除しない（再オープン時に
    /// 古い expected が一致するのを防ぐため、世代は単調に増やし続ける）。
    document_generations: RwLock<HashMap<DocumentId, u64>>,
    /// `prepare_ai_service` の完了直後に呼ぶテスト専用フック。
    /// await を跨いで `commit_config` が入った状況を外部 AI API なしで再現する。
    /// インスタンスごとに持つため、並列テスト間で干渉しない。
    #[cfg(test)]
    test_after_prepare: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// `close_document_atomic` が documents の write guard を取得した直後に呼ぶ
    /// テスト専用フック。unsaved チェックの直前に `mark_unsaved` が割り込む
    /// 状況を疑似的に再現する（実運用では documents guard がブロックする）。
    #[cfg(test)]
    test_after_documents_lock: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// `save_document_impl` が `atomic_write().await` を終えた直後に呼ぶ
    /// テスト専用フック。await 中に別編集が割り込んだ状況を外部ファイル
    /// イベントなしで再現する。インスタンスごとに持つため並列テスト間で
    /// 干渉しない。
    #[cfg(test)]
    test_after_atomic_write: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// `save_document_impl` が保存コミット直前に呼ぶテスト専用フック。
    /// 再確認後〜コミット前に force close が割り込む状況を再現する。
    #[cfg(test)]
    test_before_commit_saved: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// `update_document_content_atomic` が本文更新後・unsaved 設定前に呼ぶ
    /// テスト専用フック。全 guard を保持している間に close が割り込めない
    /// ことを再現する。インスタンスごとに持つため並列テスト間で干渉しない。
    #[cfg(test)]
    test_after_content_update: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl AppState {
    /// Create new application state（正常起動用）
    pub fn new(config: AppConfig) -> Self {
        Self::with_config_load_failed(config, false)
    }

    /// 設定読み込み失敗状態で状態を生成する。
    ///
    /// 既定値をメモリ上に保持するが、読み込み失敗状態が続く限り
    /// `commit_config` は fail-closed で保存を拒否する（R2-ER01）。
    pub fn new_with_load_failure(config: AppConfig) -> Self {
        Self::with_config_load_failed(config, true)
    }

    /// データディレクトリを注入した状態を返す（モバイル setup 用）。
    pub fn with_data_dir(mut self, data_dir: impl Into<std::path::PathBuf>) -> Self {
        self.data_dir = Some(data_dir.into());
        self
    }

    /// 注入されたデータディレクトリを返す。未注入なら `None`。
    pub fn data_dir(&self) -> Option<&std::path::Path> {
        self.data_dir.as_deref()
    }

    fn with_config_load_failed(config: AppConfig, config_load_failed: bool) -> Self {
        Self {
            config: RwLock::new(ConfigState {
                config,
                revision: 0,
                pending: false,
                config_load_failed,
            }),
            data_dir: None,
            documents: RwLock::new(HashMap::new()),
            ai_service: RwLock::new(None),
            unsaved_changes: RwLock::new(HashMap::new()),
            document_generations: RwLock::new(HashMap::new()),
            #[cfg(test)]
            test_after_prepare: std::sync::Mutex::new(None),
            #[cfg(test)]
            test_after_documents_lock: std::sync::Mutex::new(None),
            #[cfg(test)]
            test_after_atomic_write: std::sync::Mutex::new(None),
            #[cfg(test)]
            test_before_commit_saved: std::sync::Mutex::new(None),
            #[cfg(test)]
            test_after_content_update: std::sync::Mutex::new(None),
        }
    }

    /// 起動時に config.toml の読み込みに失敗したか。
    pub fn config_load_failed(&self) -> bool {
        read_lock(&self.config).config_load_failed
    }

    /// Get current configuration
    pub fn config(&self) -> AppConfig {
        read_lock(&self.config).config.clone()
    }

    /// 現在の `LintConfig` のクローンを返す。
    ///
    /// Lint はローカル処理（`MarkdownLinter`）であり AI service を必要としないため、
    /// AI 無効時でも設定を反映して実行できるようにする（返り値は clone なので
    /// 呼び出し側が書き換えても state は変化しない）。
    pub fn lint_config(&self) -> LintConfig {
        read_lock(&self.config).config.lint.clone()
    }

    /// 現在の設定と revision を同一ロック・同一時点で取得する。
    ///
    /// 設定コマンドはここで得た `expected` を後続の `commit_config` へ渡す。
    pub fn config_with_revision(&self) -> (AppConfig, u64) {
        let state = read_lock(&self.config);
        (state.config.clone(), state.revision)
    }

    /// 低レベル更新（revision を進めない）。既存のテスト用に残す。
    ///
    /// 設定コマンドの保存経路には使わず、CAS を含む `commit_config` を使うこと。
    #[cfg(test)]
    pub fn update_config(&self, config: AppConfig) -> CoreResult<()> {
        write_lock(&self.config).config = config;
        Ok(())
    }

    /// 候補設定から AI service を準備する（状態を一切変更しない）。
    ///
    /// 無効設定なら `Ok(None)`、有効設定なら生成結果を `Ok(Some(...))` で返す。
    /// 生成失敗時は `Err` を返すだけなので、config / ディスク / service は不変。
    /// ロックは保持せず、生成は呼び出し側のコミット前に完了する。
    pub async fn prepare_ai_service(
        &self,
        config: &AppConfig,
    ) -> CoreResult<Option<Arc<AiMarkdownService>>> {
        if !config.ai.enabled {
            return Ok(None);
        }
        let service = AiMarkdownService::new(config).await?;
        Ok(Some(Arc::new(service)))
    }

    /// 設定と AI service を revision CAS でまとめてコミットする。
    ///
    /// `expected` が現在の revision と不一致なら `CoreError::Conflict` を返し、
    /// config / disk / service を一切変更しない。write guard は比較と予約だけの
    /// 短いクリティカルセクションで解放し、ディスク保存はロックの外で行う
    /// （`save_config()` は read guard を取るため、ここでは候補を直接保存する）。
    pub fn commit_config(
        &self,
        expected: u64,
        config: AppConfig,
        service: Option<Arc<AiMarkdownService>>,
    ) -> CoreResult<()> {
        // --- 短い write クリティカルセクション: 失敗状態確認・比較・予約のみ ---
        let next_revision = {
            let mut state = write_lock(&self.config);
            // 起動時に config.toml を読み込めていない場合は、既定値での上書きを
            // 防ぐため一切保存しない（固定文言のみ返し、設定値は出さない）。
            if state.config_load_failed {
                return Err(CoreError::storage(CONFIG_LOAD_FAILED_MESSAGE));
            }
            // overflow は保存前に失敗させる（ADR 未決定のため fail-closed）。
            let next = expected
                .checked_add(1)
                .ok_or_else(|| CoreError::internal("configuration revision overflow"))?;
            if state.revision != expected || state.pending {
                return Err(CoreError::Conflict(
                    "Configuration changed since it was read".to_string(),
                ));
            }
            state.pending = true;
            next
        };

        // --- ロックを解放してから保存（await も guard 保持もしない） ---
        if let Err(save_error) = config.save() {
            // メモリはまだ変更していないため、旧 config / revision はそのまま。
            // 予約を保持したまま旧設定を読み、ディスクを再保存する（他コミットの
            // 割込みを防ぐ）。2 次失敗あり得る。
            let previous = read_lock(&self.config).config.clone();
            if let Err(restore_error) = previous.save() {
                write_lock(&self.config).pending = false;
                // エラーの表示文字列だけを連結し、設定値（シークレット含む）は出さない。
                return Err(CoreError::internal(format!(
                    "config save failed and rollback re-save also failed: {save_error}; {restore_error}"
                )));
            }
            write_lock(&self.config).pending = false;
            return Err(save_error);
        }

        // --- 成功時のみ、短い guard で確定（revision 前進・service 置換） ---
        // ロックは config -> ai_service の順で取得し（逆順の箇所は無い）、
        // 設定と service を不可分に反映する。
        let mut state = write_lock(&self.config);
        state.config = config;
        state.revision = next_revision;
        state.pending = false;
        *write_lock(&self.ai_service) = service;
        Ok(())
    }

    /// Initialize AI service（起動時）。fail-closed の refresh 処理を共用する。
    pub async fn init_ai_service(&self) -> CoreResult<()> {
        self.refresh_ai_service().await
    }

    /// Get AI service if available
    ///
    /// 設定で無効な場合は service の有無に関わらず None を返す。
    /// ロックは逐次取得して重ねない（デッドロック回避）。
    pub fn ai_service(&self) -> Option<Arc<AiMarkdownService>> {
        if !self.is_ai_enabled() {
            return None;
        }
        read_lock(&self.ai_service).clone()
    }

    /// Check if AI features are enabled
    pub fn is_ai_enabled(&self) -> bool {
        read_lock(&self.config).config.ai.enabled
    }

    /// Clear the in-memory AI service (設定無効化時に呼ぶ)
    pub fn disable_ai_service(&self) {
        *write_lock(&self.ai_service) = None;
    }

    /// 設定変更後に AI service を同期する（fail-closed）。
    ///
    /// 生成中は旧 service を残し、完了時に開始時点の revision を再確認する。
    /// await 中に `commit_config` が新しい config / service を確定していた場合は
    /// 生成結果を捨てて何もしない。生成失敗時も競合が無ければ service をクリアし、
    /// 「古い service は残らない」という fail-closed の契約を維持する。
    pub async fn refresh_ai_service(&self) -> CoreResult<()> {
        // 設定と revision を同じロック・同じ時点で読み、比較基準を固定する。
        let (config, expected) = self.config_with_revision();
        let prepared = self.prepare_ai_service(&config).await;

        #[cfg(test)]
        {
            // 1 回限りで解除し、callback を呼ぶ前に MutexGuard を drop する。
            let hook = self.test_after_prepare.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }

        match prepared {
            Ok(service) => {
                // read() で確認してから write() を取り直すと、その間に
                // commit_config が入り得る（TOCTOU）。write guard を保持した
                // まま revision を比較し、service 置換まで解放しない。
                // ロック順は commit_config と同じ config -> ai_service。
                // clippy は revision を読むだけと判定するが、書き込まないこと
                // 自体が CAS を壊さないための要件（意図的な排他）。
                let state = write_lock(&self.config);
                if state.revision != expected {
                    // 古い config から生成した service は捨て、commit 側を守る。
                    return Ok(());
                }
                // state（config の write guard）はこのスコープ末尾まで保持される。
                match service {
                    Some(service) => *write_lock(&self.ai_service) = Some(service),
                    // 無効設定なら disable と同義。生成前ではなく確認後に呼ぶ。
                    None => self.disable_ai_service(),
                }
                Ok(())
            }
            Err(error) => {
                // 上と同じく、確認から disable までを commit_config と排他する。
                let state = write_lock(&self.config);
                if state.revision == expected {
                    // 競合が無ければ旧 service を残さない（fail-closed）。
                    // 競合していれば commit_config の service を守る。
                    self.disable_ai_service();
                }
                Err(error)
            }
        }
    }

    /// Add a document
    ///
    /// 文書を登録・差し替える経路（open / set_document_content 等）はここを
    /// 通るため、登録ごとに世代を前進させる。成功した保存コミットは
    /// `commit_saved_document` が世代を進めるため、ここは通らない。
    /// ロック順は `documents` -> `document_generations` で、他の経路と同じにする。
    pub fn add_document(&self, document: Document) {
        let id = document.metadata.id.clone();
        let mut documents = write_lock(&self.documents);
        let mut generations = write_lock(&self.document_generations);
        documents.insert(id.clone(), document);
        // 世代は単調に増やす。overflow しても値が戻って古い expected と
        // 一致しないよう saturating で留める（実用上到達しないが fail-closed）。
        let next = generations.get(&id).copied().unwrap_or(0).saturating_add(1);
        generations.insert(id, next);
    }

    /// 文書本文の更新・世代前進・unsaved=true を単一クリティカルセクションで行う。
    ///
    /// `documents` -> `document_generations` -> `unsaved_changes` の順で
    /// write guard を同時に保持し、本文の更新から unsaved 設定までを排他する
    /// （逆順の箇所は作らない）。旧来の `get_document` -> `add_document` ->
    /// `mark_unsaved` では `add_document` が documents guard を解放した隙間に
    /// close が走り、編集が失われる／孤立フラグが残る問題があった。
    ///
    /// 文書が存在しない場合は固定文言の `DocumentNotFound` を返し、何も変更
    /// しない（既に閉じられた文書を復活させない）。本文が編集不能な場合も
    /// 固定文言の Validation を返し、世代・unsaved を一切変更しない。
    /// 成功時は更新後の文書を返す（emit は guard 解放後に呼び出し側が行う）。
    pub fn update_document_content_atomic(
        &self,
        id: &DocumentId,
        content: String,
    ) -> CoreResult<Document> {
        let mut documents = write_lock(&self.documents);
        let mut generations = write_lock(&self.document_generations);
        let mut unsaved = write_lock(&self.unsaved_changes);

        let document = documents
            .get_mut(id)
            .ok_or_else(|| CoreError::DocumentNotFound(DOCUMENT_NOT_FOUND_MESSAGE.to_string()))?;
        let text = document
            .as_text_mut()
            .ok_or_else(|| CoreError::validation("Document is not text-editable"))?;
        *text = content;

        #[cfg(test)]
        {
            // guard を保持したまま close の割込みを試すための 1 回限りフック。
            // callback を呼ぶ前に MutexGuard を drop する（再取得で死結しない）。
            let hook = self.test_after_content_update.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }

        // 世代は単調に増やす。overflow しても値が戻って古い expected と
        // 一致しないよう saturating で留める（add_document と同じ契約）。
        let next = generations.get(id).copied().unwrap_or(0).saturating_add(1);
        generations.insert(id.clone(), next);
        unsaved.insert(id.clone(), true);

        Ok(document.clone())
    }

    /// Get a document
    pub fn get_document(&self, id: &DocumentId) -> Option<Document> {
        read_lock(&self.documents).get(id).cloned()
    }

    /// 現在の文書と generation を同じロック・同じ時点で取得する。
    ///
    /// 保存コマンドはここで得た `expected` を後続の `commit_saved_document` へ
    /// 渡す。文書と世代を別々に読むとその間に編集が入り得るため、必ず両方を
    /// 同じクリティカルセクションで読む。
    pub fn document_with_generation(&self, id: &DocumentId) -> Option<(Document, u64)> {
        let documents = read_lock(&self.documents);
        let generations = read_lock(&self.document_generations);
        let document = documents.get(id)?.clone();
        let generation = generations.get(id).copied().unwrap_or(0);
        Some((document, generation))
    }

    /// 現在の generation を返す。文書が未登録なら `None`。
    #[cfg(test)]
    pub fn document_generation(&self, id: &DocumentId) -> Option<u64> {
        read_lock(&self.document_generations).get(id).copied()
    }

    /// 保存コミット（CAS）。
    ///
    /// `expected` が現在の generation と一致する場合のみ、文書を `document`
    /// で置き換えて generation を進め、unsaved をクリアする。不一致なら
    /// 固定文言の `CoreError::Conflict` を返し、文書・世代・unsaved の
    /// いずれも変更しない。比較から確定まで `documents` の write guard を
    /// 保持するため、await 後の再確認とコミットの間に編集が入っても
    /// 古い snapshot が書き戻されることはない。
    ///
    /// 文書が既に閉じられている場合も Conflict とし、古い保存が
    /// 削除済み文書を復活させない（close 側も世代を前進させる）。
    pub fn commit_saved_document(
        &self,
        id: &DocumentId,
        expected: u64,
        document: Document,
    ) -> CoreResult<()> {
        // documents -> document_generations -> unsaved_changes の順で取得する。
        let mut documents = write_lock(&self.documents);
        let mut generations = write_lock(&self.document_generations);
        // 閉じられた文書は復活させない。generation が一致していても
        // documents に無ければ競合として扱う（force close の隔挿入対策）。
        if !documents.contains_key(id) {
            return Err(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string(),
            ));
        }
        let current = generations.get(id).copied().unwrap_or(0);
        if current != expected {
            return Err(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string(),
            ));
        }
        let next = expected
            .checked_add(1)
            .ok_or_else(|| CoreError::internal("document generation overflow"))?;
        documents.insert(id.clone(), document);
        generations.insert(id.clone(), next);
        // unsaved も同じクリティカルセクションで更新し、コミット直後の
        // 編集との取り残しを防ぐ。
        write_lock(&self.unsaved_changes).insert(id.clone(), false);
        Ok(())
    }

    /// 本文更新直後に任意の処理を挟む（テスト専用フック）。
    ///
    /// 全 guard を保持したまま close コマンドを割り込ませ、unsaved 拒否を
    /// 検証するコマンド側テストからも使う。
    #[cfg(test)]
    pub(crate) fn set_after_content_update_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.test_after_content_update.lock().unwrap() = Some(Box::new(hook));
    }

    /// atomic_write 完了直後に任意の処理を挟む（テスト専用フック）。
    #[cfg(test)]
    pub fn set_after_atomic_write_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.test_after_atomic_write.lock().unwrap() = Some(Box::new(hook));
    }

    /// atomic_write 完了直後のテストフックを 1 回だけ実行する。
    #[cfg(test)]
    pub(crate) fn invoke_after_atomic_write_hook(&self) {
        let hook = self.test_after_atomic_write.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// 保存コミット直前に任意の処理を挟む（テスト専用フック）。
    #[cfg(test)]
    pub fn set_before_commit_saved_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.test_before_commit_saved.lock().unwrap() = Some(Box::new(hook));
    }

    /// 保存コミット直前のテストフックを 1 回だけ実行する。
    #[cfg(test)]
    pub(crate) fn invoke_before_commit_saved_hook(&self) {
        let hook = self.test_before_commit_saved.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Remove a document
    ///
    /// documents と unsaved_changes のロックは順番に取得・解放する（同時保持しない）。
    /// 文書が存在しない場合でも unsaved キーを削除し、孤立フラグを掃除する。
    ///
    /// `close_document_atomic` の導入で production の呼び出しは無くなったため、
    /// ADR-0208 の削除契約を unit test 専用 API として残す。
    #[cfg(test)]
    pub fn remove_document(&self, id: &DocumentId) -> Option<Document> {
        let removed = self.documents.write().unwrap().remove(id);
        self.unsaved_changes.write().unwrap().remove(id);
        removed
    }

    /// 未保存チェックと文書削除を単一クリティカルセクションで行う。
    ///
    /// `documents` -> `document_generations` -> `unsaved_changes` の順で
    /// write guard を同時に保持し、チェックから削除までを排他する
    /// （逆順の箇所は作らない）。文書を削除できた場合は世代も前進させ、
    /// 削除前に開始した保存が古い expected で復活しないようにする。
    /// `force=false` で unsaved なら固定文言の Validation を返し、何も変更しない。
    /// `force=true` なら削除する。文書が存在しない場合も `unsaved_changes` の
    /// キーを削除し、孤立フラグを掃除する既存契約を維持する（ADR-0208）。
    pub fn close_document_atomic(
        &self,
        id: &DocumentId,
        force: bool,
    ) -> CoreResult<Option<Document>> {
        // 既存の remove_document と同じく documents を先に取得する。
        let mut documents = write_lock(&self.documents);

        #[cfg(test)]
        {
            // 疑似的な隔挿入: documents guard を保持したまま mark_unsaved を
            // 割り込ませ、チェック時点の最新フラグで拒否されることを確認する。
            // 実運用の set_document_content は documents を経由するためここで
            // ブロックされるが、unsaved_changes 側からの直接割込みを模する。
            // guard は take() で 1 回限りにし、callback を呼ぶ前に drop する
            // （callback が Mutex を再取得してもデッドロックしないように）。
            let hook = self.test_after_documents_lock.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }

        // 世代も同じクリティカルセクションで保持する。
        // documents -> document_generations -> unsaved_changes の順を維持し、
        // 逆順の箇所は作らない。
        let mut generations = write_lock(&self.document_generations);
        let mut unsaved = write_lock(&self.unsaved_changes);

        if !force && unsaved.get(id).copied().unwrap_or(false) {
            return Err(CoreError::validation(DOCUMENT_UNSAVED_MESSAGE));
        }

        let removed = documents.remove(id);
        if removed.is_some() {
            // 削除前に開始した保存の CAS が一致しないよう世代を前進させる。
            let next = generations.get(id).copied().unwrap_or(0).saturating_add(1);
            generations.insert(id.clone(), next);
        }
        // 文書が存在しない場合も孤立フラグを掃除する（既存契約）。
        unsaved.remove(id);
        Ok(removed)
    }

    /// List all documents in deterministic ID order
    pub fn list_documents(&self) -> Vec<Document> {
        let mut docs: Vec<Document> = read_lock(&self.documents).values().cloned().collect();
        docs.sort_by(|a, b| a.metadata.id.0.cmp(&b.metadata.id.0));
        docs
    }

    /// Mark document as having unsaved changes
    ///
    /// 編集コマンドは `update_document_content_atomic` 経由で unsaved を立てる
    /// ため production からは呼ばれない。unit test および close の割込み再現
    /// 専用の API として `cfg(test)` でのみ公開する。
    #[cfg(test)]
    pub fn mark_unsaved(&self, id: &DocumentId) {
        write_lock(&self.unsaved_changes).insert(id.clone(), true);
    }

    /// Mark document as saved
    pub fn mark_saved(&self, id: &DocumentId) {
        write_lock(&self.unsaved_changes).insert(id.clone(), false);
    }

    /// Check if document has unsaved changes
    ///
    /// `close_document_atomic` が両 guard 保持下で同じ判定を行うため production
    /// では未使用。unit test 専用の状態確認 API として `cfg(test)` でのみ公開する。
    #[cfg(test)]
    pub fn is_unsaved(&self, id: &DocumentId) -> bool {
        read_lock(&self.unsaved_changes)
            .get(id)
            .copied()
            .unwrap_or(false)
    }

    /// Check if any document has unsaved changes
    pub fn has_unsaved_changes(&self) -> bool {
        read_lock(&self.unsaved_changes).values().any(|&v| v)
    }

    /// Save configuration to disk（テスト用。commit は再ロック回避のため直接 save する）
    #[cfg(test)]
    pub fn save_config(&self) -> CoreResult<()> {
        read_lock(&self.config).config.save()
    }
}

#[cfg(test)]
mod tests;
