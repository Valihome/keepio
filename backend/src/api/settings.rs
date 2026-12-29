use axum::extract::State;
use axum::Json;

use crate::db::{AppSettings, SettingsPatch};
use crate::error::AppError;
use crate::AppState;

/// `GET /api/v1/settings`
pub async fn get_settings(State(state): State<AppState>) -> Result<Json<AppSettings>, AppError> {
    let db = state.db.clone();
    let settings = tokio::task::spawn_blocking(move || db.get_settings())
        .await
        .map_err(|err| AppError::Internal(err.to_string()))??;

    Ok(Json(settings))
}

/// `PATCH /api/v1/settings`
pub async fn patch_settings(
    State(state): State<AppState>,
    Json(patch): Json<SettingsPatch>,
) -> Result<Json<AppSettings>, AppError> {
    validate_patch(&patch)?;

    let db = state.db.clone();
    let updated = tokio::task::spawn_blocking(move || db.update_settings(&patch))
        .await
        .map_err(|err| AppError::Internal(err.to_string()))??;

    Ok(Json(updated))
}

fn validate_patch(patch: &SettingsPatch) -> Result<(), AppError> {
    if let Some(ref theme) = patch.theme {
        let valid_theme = !theme.is_empty()
            && theme.len() <= 32
            && theme
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !valid_theme {
            return Err(AppError::BadRequest(
                "Invalid 'theme': must be a lowercase slug (e.g. 'system', 'light', 'dark')"
                    .to_string(),
            ));
        }
    }

    if let Some(ref language) = patch.language {
        if !matches!(language.as_str(), "ro" | "en") {
            return Err(AppError::BadRequest(
                "Invalid 'language': supported values are 'ro' and 'en'".to_string(),
            ));
        }
    }

    if let Some(ref profile) = patch.throttle_profile {
        if !matches!(profile.as_str(), "silent" | "balanced" | "turbo") {
            return Err(AppError::BadRequest(
                "Invalid 'throttle_profile': supported values are 'silent', 'balanced', and 'turbo'"
                    .to_string(),
            ));
        }
    }

    if let Some(days) = patch.log_retention_days {
        if !(1..=3650).contains(&days) {
            return Err(AppError::BadRequest(
                "Invalid 'log_retention_days': must be between 1 and 3650 days (recommended: 7, 30, or 90)"
                    .to_string(),
            ));
        }
    }

    Ok(())
}
