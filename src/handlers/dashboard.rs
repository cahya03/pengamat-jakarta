use crate::auth::CurrentUser;
use crate::db::begin_rls_tx;
use crate::error::AppResult;
use crate::services::agregasi::{ambil_analitik_dashboard, FilterDashboardQuery};
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;

pub async fn get_analytics(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(filter): Query<FilterDashboardQuery>,
) -> AppResult<impl IntoResponse> {
    let today = Utc::now().date_naive();
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let data = ambil_analitik_dashboard(&mut tx, today, &filter).await?;
    tx.commit().await?;
    Ok(Json(data))
}
