/*
 * Service Worker の登録（REQ-011 / ADR-0364）。
 *
 * インライン script を廃止して外部ファイルへ移すことで、CSP の
 * script-src から 'unsafe-inline' を外せる余地を残す（Trunk が生成する
 * wasm 初期化のインライン module script があるため、現時点では
 * 'unsafe-inline' を維持している。ADR-0364 参照）。
 *
 * 登録に失敗しても通常の Web アプリとして動作を継続する。
 */
if ("serviceWorker" in navigator && window.isSecureContext) {
  window.addEventListener("load", () => {
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(() => {
      // PWA 機能が使えなくても閲覧・編集は継続する。
    });
  });
}
