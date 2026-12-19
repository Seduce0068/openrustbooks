//! Import JSON size and structure validation (split from web/src/storage.rs).

use serde::de::DeserializeSeed;

/// インポート JSON のサイズ上限（8 MiB）。
///
/// core::io::DEFAULT_MAX_READ_BYTES（256 MiB）は EPUB などのバイナリを
/// ストリーミングで読むための上限であり、そのまま JSON に流用すると
/// `serde_json::Value` の展開で元テキストに加えて数百 MB のツリーを確保し、
/// ブラウザタブのヒープを枯渇させ得る。したがって core の上限からは導出せず、
/// バックアップ JSON 専用の実用値として固定する（R3-SE01 / ADR-0317）。
pub(crate) const IMPORT_JSON_MAX_BYTES: f64 = 8.0 * 1024.0 * 1024.0;

/// 上限超過のインポートを拒否する際の固定文言。
/// パス・サイズ値・ファイル名・キー・値は一切出さない（R3-IV01）。
pub(crate) const IMPORT_JSON_TOO_LARGE_MESSAGE: &str = "ファイルが大きすぎます。";

/// 構造制限の固定上限。正規のエクスポートはトップレベル 5 キー、
/// positions / settings は高々数千件、深さは 4 程度なので、これらは
/// 十分に余裕のある拒否閾値である。上限値は利用者向け文言へ出さない。
pub(crate) const IMPORT_JSON_MAX_TOP_LEVEL_KEYS: usize = 64;
pub(crate) const IMPORT_JSON_MAX_SECTION_KEYS: usize = 10_000;
pub(crate) const IMPORT_JSON_MAX_SETTINGS_KEYS: usize = 64;
pub(crate) const IMPORT_JSON_MAX_STRING_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const IMPORT_JSON_MAX_DEPTH: usize = 16;
/// ノード総数の上限。バイト上限内でも `[null,...]` のような入力で
/// Value のノード数が膨らむため、全体の確保量もここで抑える。
pub(crate) const IMPORT_JSON_MAX_NODES: usize = 20_000;

/// `file.text()` の前に呼ぶ fail-closed なサイズ検査。
/// NaN・無限大・負値も fail-closed として上限超過扱いにする。
pub(crate) fn import_json_exceeds_limit(size: f64) -> bool {
    !size.is_finite() || !(0.0..=IMPORT_JSON_MAX_BYTES).contains(&size)
}

/// 構造走査中のコンテナ種別。トップレベルの positions / settings だけを
/// 個別のキー上限で検査し、それ以外は一律のセクション上限を適用する。
#[derive(Clone, Copy)]
pub(crate) enum ImportJsonSection {
    Root,
    Positions,
    Settings,
    Other,
}

/// `serde_json::Value` を組み立てる前に構造を走査するビジター。
///
/// 各ノードの確保をカウントし、キー数・文字列長・深さ・ノード総数が
/// 固定上限を超えた時点で打ち切る。エラー文言は内部で捨てられ、
/// 利用者には `IMPORT_JSON_TOO_LARGE_MESSAGE` だけが返る。
pub(crate) struct ImportJsonStructureVisitor<'a> {
    pub(crate) depth: usize,
    pub(crate) section: ImportJsonSection,
    pub(crate) budget: &'a std::cell::Cell<usize>,
}

impl<'a> ImportJsonStructureVisitor<'a> {
    /// 1 ノード分の予算を消費する。
    pub(crate) fn charge(&self) -> Result<(), String> {
        let used = self.budget.get();
        if used >= IMPORT_JSON_MAX_NODES {
            return Err("node budget exceeded".to_string());
        }
        self.budget.set(used + 1);
        Ok(())
    }

    /// キー・値の文字列長を検査する。
    pub(crate) fn check_string(value: &str) -> Result<(), String> {
        if value.len() > IMPORT_JSON_MAX_STRING_BYTES {
            return Err("string length exceeded".to_string());
        }
        Ok(())
    }
}

impl<'de, 'a> serde::de::Visitor<'de> for ImportJsonStructureVisitor<'a> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value within import limits")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        if self.depth > IMPORT_JSON_MAX_DEPTH {
            return Err(serde::de::Error::custom("depth exceeded"));
        }
        self.charge().map_err(serde::de::Error::custom)?;
        let key_limit = match self.section {
            ImportJsonSection::Root => IMPORT_JSON_MAX_TOP_LEVEL_KEYS,
            ImportJsonSection::Settings => IMPORT_JSON_MAX_SETTINGS_KEYS,
            ImportJsonSection::Positions | ImportJsonSection::Other => IMPORT_JSON_MAX_SECTION_KEYS,
        };
        let mut count = 0_usize;
        while let Some(key) = map.next_key::<String>()? {
            count += 1;
            if count > key_limit {
                return Err(serde::de::Error::custom("key count exceeded"));
            }
            Self::check_string(&key).map_err(serde::de::Error::custom)?;
            let child_section = match self.section {
                ImportJsonSection::Root if key == "positions" => ImportJsonSection::Positions,
                ImportJsonSection::Root if key == "settings" => ImportJsonSection::Settings,
                _ => ImportJsonSection::Other,
            };
            map.next_value_seed(ImportJsonStructureSeed {
                depth: self.depth + 1,
                section: child_section,
                budget: self.budget,
            })?;
        }
        Ok(())
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        if self.depth > IMPORT_JSON_MAX_DEPTH {
            return Err(serde::de::Error::custom("depth exceeded"));
        }
        self.charge().map_err(serde::de::Error::custom)?;
        let mut count = 0_usize;
        while seq
            .next_element_seed(ImportJsonStructureSeed {
                depth: self.depth + 1,
                section: ImportJsonSection::Other,
                budget: self.budget,
            })?
            .is_some()
        {
            count += 1;
            if count > IMPORT_JSON_MAX_SECTION_KEYS {
                return Err(serde::de::Error::custom("element count exceeded"));
            }
        }
        Ok(())
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)?;
        Self::check_string(value).map_err(E::custom)
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.visit_str(&value)
    }

    fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }
}

/// 再帰的な構造走査のためのシード。
pub(crate) struct ImportJsonStructureSeed<'a> {
    pub(crate) depth: usize,
    pub(crate) section: ImportJsonSection,
    pub(crate) budget: &'a std::cell::Cell<usize>,
}

impl<'de, 'a> DeserializeSeed<'de> for ImportJsonStructureSeed<'a> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::de::Deserializer<'de>,
    {
        deserializer.deserialize_any(ImportJsonStructureVisitor {
            depth: self.depth,
            section: self.section,
            budget: self.budget,
        })
    }
}

/// 構造走査の失敗種別。構文エラーは既存の「JSON の解析に失敗しました」へ、
/// 上限超過は `IMPORT_JSON_TOO_LARGE_MESSAGE` へ変換するため区別する。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ImportJsonStructureError {
    Syntax,
    Limit,
}

/// `serde_json::Value` 化の前に、構造が固定上限内かどうかを判定する。
/// Value を一切組み立てないため、拒否時のヒープ確保を抑えられる。
/// 上限超過は `Limit`、JSON として不正な構文は `Syntax` を返す。
pub(crate) fn import_json_structure_allowed(raw: &str) -> Result<(), ImportJsonStructureError> {
    let budget = std::cell::Cell::new(0_usize);
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let result = ImportJsonStructureSeed {
        depth: 1,
        section: ImportJsonSection::Root,
        budget: &budget,
    }
    .deserialize(&mut deserializer);
    match result {
        Ok(()) => Ok(()),
        // 上限超過は `serde::de::Error::custom` 由来なので serde_json では
        // Category::Data になる。それ以外は構文エラーとして扱い、既存の
        // 解析エラー文言を維持する（E2E の文言・check 名は変更しない）。
        Err(error) => match error.classify() {
            serde_json::error::Category::Data => Err(ImportJsonStructureError::Limit),
            serde_json::error::Category::Syntax
            | serde_json::error::Category::Eof
            | serde_json::error::Category::Io => Err(ImportJsonStructureError::Syntax),
        },
    }
}
