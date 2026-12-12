use crate::{
    ApiError, AppState,
    http::common::{
        api_error::ErrorBody,
        middleware::auth::entities::UserIdentity,
        response::{PaginatedResponse, Response},
        validator::{ValidatedJson, ValidatedQuery},
    },
};
use axum::{
    Extension,
    body::Body,
    extract::{Path, State},
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use chrono::NaiveDate;
use plannify_driver_api_core::domain::workday::{
    entities::{
        CreateWorkdayParams, CreateWorkdayRequest, GetWorkdayDocumentsByYearResponse,
        GetWorkdaysByMonthParams, GetWorkdaysByPeriodParams, GetWorkdaysGarbageParams,
        UpcomingWorkdayDocument, UpdateWorkdayRequest, Workday, WorkdayCreationLimit,
        WorkdayGarbage, workday_archive_file_name,
    },
    port::WorkdayService,
};

#[tracing::instrument(
    name = "get_workday_by_date",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        date = %date,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/{date}",
    tag = "workdays",
    description = "Retrieve a workday for a specific date",
    params(
        ("date" = NaiveDate, Path, description = "The date of the workday to retrieve")
    ),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday retrieved successfully", body = Workday),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 404, description = "Workday not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_workday_by_date(
    Path(date): Path<NaiveDate>,
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<Workday>, ApiError> {
    let workday = state
        .service
        .get_workday_by_date(user_identity.user_id, date)
        .await?;

    Ok(Response::ok(workday))
}

#[tracing::instrument(
    name = "get_all_workdays_month",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        month = %query.month,
        year = %query.year,
        count = tracing::field::Empty,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/month",
    tag = "workdays",
    description = "Retrieve workdays for a specific month and year",
    params(GetWorkdaysByMonthParams),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Monthly workdays retrieved successfully", body = Vec<Workday>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_all_workdays_month(
    ValidatedQuery(query): ValidatedQuery<GetWorkdaysByMonthParams>,
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<Vec<Workday>>, ApiError> {
    let workdays = state
        .service
        .get_workdays_by_month(user_identity.user_id, query.month, query.year)
        .await?;

    tracing::Span::current().record("count", workdays.len());

    Ok(Response::ok(workdays))
}

#[tracing::instrument(
    name = "get_all_workdays_period",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        from = %query.from,
        to = %query.to,
        page = %query.page,
        limit = %query.limit,
        count = tracing::field::Empty,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays",
    tag = "workdays",
    description = "Retrieve workdays for a specific period with pagination",
    params(GetWorkdaysByPeriodParams),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Period workdays retrieved successfully", body = PaginatedResponse<Workday>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_all_workdays_period(
    ValidatedQuery(query): ValidatedQuery<GetWorkdaysByPeriodParams>,
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<PaginatedResponse<Workday>>, ApiError> {
    let (workdays, total_count) = state
        .service
        .get_workdays_by_period(
            user_identity.user_id,
            query.from,
            query.to,
            query.page,
            query.limit,
        )
        .await?;

    tracing::Span::current().record("count", workdays.len());

    let response_workdays: PaginatedResponse<Workday> = PaginatedResponse {
        data: workdays,
        total: total_count,
        page: query.page,
    };

    Ok(Response::ok(response_workdays))
}

#[tracing::instrument(
    name = "create_workday",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        date = %request.date,
    )
)]
#[utoipa::path(
    post,
    path = "/workdays",
    tag = "workdays",
    description = "Create a new workday",
    request_body = CreateWorkdayRequest,
    params(CreateWorkdayParams),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 201, description = "Workday created successfully", body = Workday),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "A document has already been generated for this month", body = ErrorBody),
        (status = 403, description = "The workday quota for the current window has been exceeded", body = ErrorBody),
        (status = 409, description = "Workday already exists, active or in the garbage (retry with force=true to overwrite it)", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn create_workday(
    ValidatedQuery(query): ValidatedQuery<CreateWorkdayParams>,
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    ValidatedJson(request): ValidatedJson<CreateWorkdayRequest>,
) -> Result<Response<Workday>, ApiError> {
    let workday = state
        .service
        .create_workday(user_identity.user_id, request, query.force)
        .await?;

    Ok(Response::created(workday.to_workday()))
}

#[tracing::instrument(
    name = "get_workday_creation_limit",
    skip_all,
    fields(user_id = %user_identity.user_id)
)]
#[utoipa::path(
    get,
    path = "/workdays/creation-limit",
    tag = "workdays",
    description = "Retrieve the driver's workday creation quota and how much of it is left for the current window",
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday creation limit retrieved successfully", body = WorkdayCreationLimit),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_workday_creation_limit(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<WorkdayCreationLimit>, ApiError> {
    let limit = state
        .service
        .get_workday_creation_limit(user_identity.user_id)
        .await?;

    Ok(Response::ok(limit))
}

#[tracing::instrument(
    name = "update_workday",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        date = %request.date,
    )
)]
#[utoipa::path(
    put,
    path = "/workdays",
    tag = "workdays",
    description = "Update an existing workday",
    request_body = UpdateWorkdayRequest,
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday updated successfully", body = Workday),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "A document has already been generated for this month", body = ErrorBody),
        (status = 404, description = "Workday not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn update_workday(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    ValidatedJson(request): ValidatedJson<UpdateWorkdayRequest>,
) -> Result<Response<Workday>, ApiError> {
    let workday = state
        .service
        .update_workday(user_identity.user_id, request)
        .await?;

    Ok(Response::ok(workday.to_workday()))
}

#[tracing::instrument(
    name = "delete_workday",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        date = %date,
    )
)]
#[utoipa::path(
    delete,
    path = "/workdays/{date}",
    tag = "workdays",
    description = "Delete a workday by date",
    params(
        ("date" = NaiveDate, Path, description = "The date of the workday to delete")
    ),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday deleted successfully"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "A document has already been generated for this month", body = ErrorBody),
        (status = 404, description = "Workday not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn delete_workday(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    Path(date): Path<NaiveDate>,
) -> Result<Response<()>, ApiError> {
    state
        .service
        .create_workday_garbage(user_identity.user_id, date)
        .await?;

    Ok(Response::ok(()))
}

#[tracing::instrument(
    name = "get_all_workdays_garbage",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        page = %query.page,
        limit = %query.limit,
        count = tracing::field::Empty,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/garbage",
    tag = "workdays/garbage",
    description = "Retrieve workdays garbage with pagination",
    params(GetWorkdaysGarbageParams),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workdays garbage retrieved successfully", body = PaginatedResponse<WorkdayGarbage>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_all_workday_garbage(
    ValidatedQuery(query): ValidatedQuery<GetWorkdaysGarbageParams>,
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<PaginatedResponse<WorkdayGarbage>>, ApiError> {
    let (workdays, total_count) = state
        .service
        .get_workdays_garbage(user_identity.user_id, query.page, query.limit)
        .await?;

    tracing::Span::current().record("count", workdays.len());

    Ok(Response::ok(PaginatedResponse {
        data: workdays.iter().map(|w| w.to_workday_garbage()).collect(),
        total: total_count,
        page: query.page,
    }))
}

#[tracing::instrument(
    name = "delete_workday_garbage",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        date = %date,
    )
)]
#[utoipa::path(
    delete,
    path = "/workdays/garbage/{date}",
    tag = "workdays/garbage",
    description = "Delete a workday garbage and restore the workday",
    params(
        ("date" = NaiveDate, Path, description = "The date of the workday garbage to delete")
    ),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday garbage deleted successfully"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "A document has already been generated for this month", body = ErrorBody),
        (status = 404, description = "Workday garbage not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn delete_workday_garbage(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    Path(date): Path<NaiveDate>,
) -> Result<Response<()>, ApiError> {
    state
        .service
        .delete_workday_garbage(user_identity.user_id, date)
        .await?;

    Ok(Response::ok(()))
}

#[tracing::instrument(
    name = "get_workday_documents",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/documents/year",
    tag = "workdays/documents",
    description = "Retrieve years with workday documents",
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday document years retrieved successfully", body = Vec<i32>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_workday_documents(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<Vec<i32>>, ApiError> {
    let documents = state
        .service
        .get_workday_documents(user_identity.user_id)
        .await?;

    tracing::Span::current().record("count", documents.len());

    Ok(Response::ok(documents))
}

#[tracing::instrument(
    name = "get_workday_documents_by_year",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        year = %year,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/documents/{year}",
    tag = "workdays/documents",
    description = "Retrieve months with workday documents for a specific year",
    params(
        ("year" = i32, Path, description = "The year of the workday documents to retrieve")
    ),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Workday document months retrieved successfully", body = GetWorkdayDocumentsByYearResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_workday_documents_by_year(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    Path(year): Path<i32>,
) -> Result<Response<GetWorkdayDocumentsByYearResponse>, ApiError> {
    let documents = state
        .service
        .get_workday_documents_by_year(user_identity.user_id, year)
        .await?;

    tracing::Span::current().record("count", documents.len());

    Ok(Response::ok(documents))
}

#[tracing::instrument(
    name = "get_upcoming_workday_documents",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/documents/upcoming",
    tag = "workdays/documents",
    description = "Retrieve the months whose workday document will be generated on the 1st of next month",
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "Upcoming workday documents retrieved successfully", body = Vec<UpcomingWorkdayDocument>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_upcoming_workday_documents(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
) -> Result<Response<Vec<UpcomingWorkdayDocument>>, ApiError> {
    let documents = state
        .service
        .get_upcoming_workday_documents(user_identity.user_id)
        .await?;

    tracing::Span::current().record("count", documents.len());

    Ok(Response::ok(documents))
}

#[tracing::instrument(
    name = "get_workday_document_by_month",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        year = %year,
        month = %month,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/documents/{year}/{month}",
    tag = "workdays/documents",
    description = "Download monthly workday report as PDF",
    params(
        ("year" = i32, Path, description = "Year"),
        ("month" = i32, Path, description = "Month (1-12)")
    ),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "PDF file", body = [u8]),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 404, description = "No document for this month", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_workday_document_by_month(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    Path((year, month)): Path<(i32, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    if !(1..=12).contains(&month) {
        return Err(ApiError::BadRequest {
            error_code: "INVALID_MONTH".to_string(),
            content: None,
        });
    }

    let pdf = state
        .service
        .get_workday_document_by_month(user_identity.user_id, month, year)
        .await?;

    let pdf = pdf.ok_or_else(|| ApiError::NotFound {
        error_code: "DOCUMENT_NOT_FOUND".to_string(),
    })?;

    let filename = format!("workdays-{}-{:02}.pdf", year, month);
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pdf"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::try_from(format!("attachment; filename=\"{}\"", filename))
            .unwrap_or(HeaderValue::from_static("attachment")),
    );

    Ok((StatusCode::OK, (headers, Body::from(pdf.to_vec()))))
}

#[tracing::instrument(
    name = "get_workday_archive_by_month",
    skip_all,
    fields(
        user_id = %user_identity.user_id,
        year = %year,
        month = %month,
    )
)]
#[utoipa::path(
    get,
    path = "/workdays/documents/{year}/{month}/archive",
    tag = "workdays/documents",
    description = "Download the month's workdays as CSV (stored archive once the month is archived)",
    params(
        ("year" = i32, Path, description = "Year"),
        ("month" = i32, Path, description = "Month (1-12)")
    ),
    security(
        ("bearer_auth" = [])
    ),
    responses(
        (status = 200, description = "CSV file", body = String, content_type = "text/csv"),
        (status = 400, description = "Invalid month", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 404, description = "No workday for this month", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody)
    )
)]
pub async fn get_workday_archive_by_month(
    State(state): State<AppState>,
    Extension(user_identity): Extension<UserIdentity>,
    Path((year, month)): Path<(i32, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    if !(1..=12).contains(&month) {
        return Err(ApiError::BadRequest {
            error_code: "INVALID_MONTH".to_string(),
            content: None,
        });
    }

    let csv = state
        .service
        .get_workday_archive_by_month(user_identity.user_id, month, year)
        .await?
        .ok_or_else(|| ApiError::NotFound {
            error_code: "ARCHIVE_NOT_FOUND".to_string(),
        })?;

    let filename = workday_archive_file_name(month, year);
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::try_from(format!("attachment; filename=\"{}\"", filename))
            .unwrap_or(HeaderValue::from_static("attachment")),
    );

    Ok((StatusCode::OK, (headers, Body::from(csv))))
}
