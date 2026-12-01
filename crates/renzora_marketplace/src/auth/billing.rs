//! renzora.com credits, donations, and creator-onboarding API client.
//!
//! Everything is denominated in **credits** (1 credit = $0.10). Real money
//! enters only via Stripe: buying credits (`topup`) and creator payout
//! onboarding (`connect`) both return a hosted URL the editor opens in the
//! browser — card details are never handled in-app. Native-only blocking HTTP.

use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use super::client::{api_base, get_json, post_json, require_token};
use super::session::AuthSession;

/// 1 credit = $0.10 USD.
pub const CREDIT_USD_CENTS: i64 = 10;

/// Credits as the dollars renzora.com shows them as: `10` → `"$1.00"`.
/// The API, the session and every request stay in credits; only what a
/// person reads is dollars, matching the website.
pub fn usd(credits: i64) -> String {
    let cents = credits.saturating_mul(CREDIT_USD_CENTS);
    let sign = if cents < 0 { "-" } else { "" };
    let c = cents.unsigned_abs();
    format!("{sign}${}.{:02}", c / 100, c % 100)
}

/// A typed dollar amount (`"5"`, `"1.50"`, `"$2"`) as whole credits, rounded
/// to the nearest credit. `None` for anything that isn't a non-negative
/// number.
pub fn parse_usd(s: &str) -> Option<i64> {
    let v: f64 = s.trim().trim_start_matches('$').trim().parse().ok()?;
    if !v.is_finite() || v < 0.0 {
        return None;
    }
    Some((v * 100.0 / CREDIT_USD_CENTS as f64).round() as i64)
}

/// Pull a hosted URL out of a Stripe endpoint response, tolerating the exact
/// key the server uses (`url` / `checkout_url` / `onboard_url` / …).
#[cfg(not(target_arch = "wasm32"))]
fn extract_url(v: &serde_json::Value) -> Result<String, String> {
    for k in ["url", "checkout_url", "onboard_url", "account_link", "link"] {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            return Ok(s.to_string());
        }
    }
    Err("Server did not return a payment URL".to_string())
}

// ── Creator onboarding ───────────────────────────────────────────────────────

/// Creator-onboarding state (three booleans the wizard steps off).
/// `GET /api/creator/onboard-status`.
#[derive(Deserialize, Clone, Copy, Default, Debug)]
pub struct OnboardStatus {
    #[serde(default)]
    pub policy_accepted: bool,
    #[serde(default)]
    pub stripe_connected: bool,
    #[serde(default)]
    pub stripe_onboarded: bool,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn onboard_status(session: &AuthSession) -> Result<OnboardStatus, String> {
    let token = require_token(session)?;
    get_json(&format!("{}/api/creator/onboard-status", api_base()), Some(token))
}

/// Accept the creator agreement. `POST /api/creator/accept-policy`.
#[cfg(not(target_arch = "wasm32"))]
pub fn accept_policy(session: &AuthSession) -> Result<serde_json::Value, String> {
    let token = require_token(session)?;
    post_json(
        &format!("{}/api/creator/accept-policy", api_base()),
        &serde_json::json!({}),
        Some(token),
    )
}

/// Begin Stripe Connect payout onboarding; returns a hosted URL to open in the
/// browser. `POST /api/credits/connect/onboard`.
#[cfg(not(target_arch = "wasm32"))]
pub fn start_connect_onboarding(session: &AuthSession) -> Result<String, String> {
    let token = require_token(session)?;
    let v: serde_json::Value = post_json(
        &format!("{}/api/credits/connect/onboard", api_base()),
        &serde_json::json!({}),
        Some(token),
    )?;
    extract_url(&v)
}

// ── Buy credits (Stripe Checkout) ────────────────────────────────────────────

/// Start a credit top-up; returns a Stripe Checkout URL to open in the browser.
/// `POST /api/credits/topup` (min 50 credits).
#[cfg(not(target_arch = "wasm32"))]
pub fn topup_checkout_url(session: &AuthSession, amount: i64) -> Result<String, String> {
    let token = require_token(session)?;
    let v: serde_json::Value = post_json(
        &format!("{}/api/credits/topup", api_base()),
        &serde_json::json!({ "amount": amount }),
        Some(token),
    )?;
    extract_url(&v)
}

// ── Donations (spend credits, support the platform) ──────────────────────────

#[derive(Serialize)]
struct DonateBody<'a> {
    amount: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
    anonymous: bool,
}

#[derive(Deserialize, Debug)]
pub struct DonateResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub amount: i64,
    #[serde(default)]
    pub total_donated: i64,
}

/// Donate credits to the platform. `POST /api/credits/donate` (min 1 credit).
#[cfg(not(target_arch = "wasm32"))]
pub fn donate(
    session: &AuthSession,
    amount: i64,
    message: Option<&str>,
    anonymous: bool,
) -> Result<DonateResponse, String> {
    let token = require_token(session)?;
    post_json(
        &format!("{}/api/credits/donate", api_base()),
        &DonateBody { amount, message, anonymous },
        Some(token),
    )
}

#[derive(Deserialize, Default)]
pub struct DonationTotal {
    #[serde(default)]
    pub total: i64,
}

/// Total credits donated to the platform (public). `GET /api/credits/donate/total`.
#[cfg(not(target_arch = "wasm32"))]
pub fn donation_total() -> Result<DonationTotal, String> {
    get_json(&format!("{}/api/credits/donate/total", api_base()), None)
}

#[derive(Deserialize, Clone, Debug)]
pub struct DonationLeader {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub total: i64,
}

/// Top donors (public; anonymous entries hide identity). `GET /api/credits/donate/leaderboard`.
#[cfg(not(target_arch = "wasm32"))]
pub fn donation_leaderboard() -> Result<Vec<DonationLeader>, String> {
    get_json(&format!("{}/api/credits/donate/leaderboard", api_base()), None)
}

#[cfg(test)]
mod money_tests {
    use super::{parse_usd, usd};

    #[test]
    fn credits_show_as_dollars() {
        assert_eq!(usd(0), "$0.00");
        assert_eq!(usd(1), "$0.10");
        assert_eq!(usd(10), "$1.00");
        assert_eq!(usd(105), "$10.50");
        assert_eq!(usd(-25), "-$2.50");
    }

    #[test]
    fn typed_dollars_become_credits() {
        assert_eq!(parse_usd("5"), Some(50));
        assert_eq!(parse_usd(" $1.50 "), Some(15));
        assert_eq!(parse_usd("0.1"), Some(1));
        assert_eq!(parse_usd("2.99"), Some(30));
        assert_eq!(parse_usd("-1"), None);
        assert_eq!(parse_usd("abc"), None);
        assert_eq!(parse_usd(""), None);
    }
}
