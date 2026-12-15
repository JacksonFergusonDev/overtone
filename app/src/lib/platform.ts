/**
 * Returns true when running inside an Android WebView or Android browser.
 */
export function isAndroid(): boolean {
  return (
    typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent)
  );
}
