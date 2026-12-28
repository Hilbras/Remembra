//! Webhook subscriptions and delivery log (ported from Remembra webhooks.ts).
//!
//! `REMEMBRA_WEBHOOKS` is a JSON array of
//! `{ "url": "...", "events": ["memory.store", ...], "secret"?: "..." }`.
//! Delivery is recorded in-process; the HTTP sender is pluggable.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};

/// One webhook subscription.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookSubscription {
    pub url: String,
    #[serde(default = "default_events")]
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

fn default_events() -> Vec<String> {
    vec!["*".to_string()]
}

impl WebhookSubscription {
    /// Whether this subscription matches an event name.
    #[must_use]
    pub fn matches(&self, event: &str) -> bool {
        self.events.iter().any(|pattern| {
            pattern == "*" || pattern == event || pattern.starts_with(&format!("{event}."))
        })
    }
}

/// Parse `REMEMBRA_WEBHOOKS` into subscriptions.
pub fn parse_webhook_subscriptions(raw: Option<&str>) -> Result<Vec<WebhookSubscription>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let subscriptions: Vec<WebhookSubscription> = serde_json::from_str(raw).map_err(|e| {
        RememberaError::InvalidInput(format!("REMEMBRA_WEBHOOKS is not valid JSON: {e}"))
    })?;
    for subscription in &subscriptions {
        let url = subscription.url.as_str();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(RememberaError::InvalidInput(format!(
                "webhook url \"{url}\" must be http(s)"
            )));
        }
    }
    Ok(subscriptions)
}

/// One recorded delivery attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookDelivery {
    pub url: String,
    pub event: String,
    pub payload: serde_json::Value,
    pub delivered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Optional transport that performs the actual HTTP delivery.
pub type WebhookTransport<'a> =
    &'a dyn Fn(&str, &str, &serde_json::Value) -> std::result::Result<(), String>;

/// In-process webhook dispatcher with an optional transport.
pub struct WebhookDispatcher {
    subscriptions: Vec<WebhookSubscription>,
    deliveries: Mutex<Vec<WebhookDelivery>>,
}

impl WebhookDispatcher {
    /// Build from subscriptions.
    #[must_use]
    pub fn new(subscriptions: Vec<WebhookSubscription>) -> Self {
        Self {
            subscriptions,
            deliveries: Mutex::new(Vec::new()),
        }
    }

    /// Build from `REMEMBRA_WEBHOOKS`.
    pub fn from_env() -> Result<Self> {
        Ok(Self::new(parse_webhook_subscriptions(
            std::env::var("REMEMBRA_WEBHOOKS").ok().as_deref(),
        )?))
    }

    /// Whether any subscription matches.
    #[must_use]
    pub fn has_subscribers(&self, event: &str) -> bool {
        self.subscriptions.iter().any(|s| s.matches(event))
    }

    /// Record an event for every matching subscription.
    ///
    /// `remote_delivery` performs the actual send; `None` records the attempt
    /// as delivered locally (useful in tests and single-process mode).
    pub fn emit(
        &self,
        event: &str,
        payload: &serde_json::Value,
        remote_delivery: Option<WebhookTransport<'_>>,
    ) {
        let mut deliveries = self.deliveries.lock().unwrap_or_else(|e| e.into_inner());
        for subscription in &self.subscriptions {
            if !subscription.matches(event) {
                continue;
            }
            let result = match remote_delivery {
                Some(send) => send(&subscription.url, event, payload),
                None => Ok(()),
            };
            deliveries.push(WebhookDelivery {
                url: subscription.url.clone(),
                event: event.to_string(),
                payload: payload.clone(),
                delivered: result.is_ok(),
                error: result.err(),
            });
        }
    }

    /// Recorded deliveries (most recent last).
    #[must_use]
    pub fn deliveries(&self) -> Vec<WebhookDelivery> {
        self.deliveries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}
