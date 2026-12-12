use chrono::{Datelike, Months, NaiveDate, Utc};
use tracing::error;
use uuid::Uuid;

use crate::{
    Service,
    domain::{
        document::port::DocumentExternalRepository,
        driver::port::{DriverCacheKeyType, DriverCacheRepository, DriverDatabaseRepository},
        health::port::HealthRepository,
        mail::port::{MailCacheRepository, MailDatabaseRepository, MailSmtpRepository},
        storage::port::StorageRepository,
        update::port::{UpdateCacheRepository, UpdateDatabaseRepository},
        workday::{
            entities::{
                CreateWorkdayRequest, UpcomingWorkdayDocument, UpdateWorkdayRequest, Workday,
                WorkdayCreationLimit, WorkdayDocumentInformation, WorkdayGarbageRow, WorkdayRow,
                document_generation_account_cutoff, document_generation_cutoff, workdays_to_csv,
            },
            port::{WorkdayCacheRepository, WorkdayDatabaseRepository, WorkdayService},
        },
    },
    infrastructure::workday::repositories::error::WorkdayError,
};

impl<H, DD, DC, WD, WC, MS, MD, MC, UD, UC, DE, DS, DID, DIC>
    Service<H, DD, DC, WD, WC, MS, MD, MC, UD, UC, DE, DS, DID, DIC>
where
    H: HealthRepository,
    DD: DriverDatabaseRepository,
    DC: DriverCacheRepository,
    WD: WorkdayDatabaseRepository,
    WC: WorkdayCacheRepository,
    MS: MailSmtpRepository,
    MD: MailDatabaseRepository,
    MC: MailCacheRepository,
    UD: UpdateDatabaseRepository,
    UC: UpdateCacheRepository,
    DE: DocumentExternalRepository,
    DS: StorageRepository,
    DID: crate::domain::driver_information::port::DriverInformationDatabaseRepository,
    DIC: crate::domain::driver_information::port::DriverInformationCacheRepository,
{
    /// Number of workday creations left for `driver_id` within the current window.
    /// Defaults to the full quota when the driver has not created any workday yet.
    async fn get_remaining_workday_creations(&self, driver_id: Uuid) -> Result<i64, WorkdayError> {
        let (key, _ttl) = self
            .driver_cache_repository
            .get_key_by_type(driver_id, DriverCacheKeyType::WorkdayCreationLimitation);

        let remaining = self
            .driver_cache_repository
            .get_redis(key)
            .await
            .map_err(|e| {
                error!("Failed to read workday creation counter: {}", e);
                WorkdayError::Internal
            })?
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(self.config.workday_creation_limit);

        Ok(remaining)
    }
}

impl<H, DD, DC, WD, WC, MS, MD, MC, UD, UC, DE, DS, DID, DIC> WorkdayService
    for Service<H, DD, DC, WD, WC, MS, MD, MC, UD, UC, DE, DS, DID, DIC>
where
    H: HealthRepository,
    DD: DriverDatabaseRepository,
    DC: DriverCacheRepository,
    WD: WorkdayDatabaseRepository,
    WC: WorkdayCacheRepository,
    MS: MailSmtpRepository,
    MD: MailDatabaseRepository,
    MC: MailCacheRepository,
    UD: UpdateDatabaseRepository,
    UC: UpdateCacheRepository,
    DE: DocumentExternalRepository,
    DS: StorageRepository,
    DID: crate::domain::driver_information::port::DriverInformationDatabaseRepository,
    DIC: crate::domain::driver_information::port::DriverInformationCacheRepository,
{
    #[tracing::instrument(
        name = "workday_service.get_workday_by_date",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %date,
        )
    )]
    async fn get_workday_by_date(
        &self,
        driver_id: Uuid,
        date: NaiveDate,
    ) -> Result<Workday, WorkdayError> {
        let workday = self
            .workday_database_repository
            .get_workday_by_date(driver_id, date)
            .await?;

        if let Some(existing_workday) = workday {
            Ok(existing_workday.to_workday())
        } else {
            Err(WorkdayError::WorkdayNotFound)
        }
    }

    #[tracing::instrument(
        name = "workday_service.get_workdays_by_month",
        skip(self),
        fields(
            driver_id = %driver_id,
            month = %month,
            year = %year,
        )
    )]
    async fn get_workdays_by_month(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
    ) -> Result<Vec<Workday>, WorkdayError> {
        let cached_workdays = self
            .workday_cache_repository
            .get_workdays_by_month(driver_id, month, year)
            .await?;
        if let Some(cached_workdays) = cached_workdays {
            tracing::Span::current().record("cache.hit", true);
            return Ok(cached_workdays);
        }

        tracing::Span::current().record("cache.hit", false);

        let workdays = self
            .workday_database_repository
            .get_workdays_by_month(driver_id, month, year)
            .await?;
        let workdays_transformed: Vec<Workday> = workdays.iter().map(|w| w.to_workday()).collect();

        self.workday_cache_repository
            .set_workdays_by_month(driver_id, month, year, workdays_transformed.clone())
            .await?;

        Ok(workdays_transformed)
    }

    #[tracing::instrument(
        name = "workday_service.get_workdays_by_period",
        skip(self),
        fields(
            driver_id = %driver_id,
            start_date = %start_date,
            end_date = %end_date,
            page = %page,
            limit = %limit,
            cache.hit = tracing::field::Empty,
        )
    )]
    async fn get_workdays_by_period(
        &self,
        driver_id: Uuid,
        start_date: NaiveDate,
        end_date: NaiveDate,
        page: u32,
        limit: u32,
    ) -> Result<(Vec<Workday>, u32), WorkdayError> {
        let cached_workdays = self
            .workday_cache_repository
            .get_workdays_by_period(driver_id, start_date, end_date, page, limit)
            .await?;
        if let Some((cached_workdays, total_count)) = cached_workdays {
            tracing::Span::current().record("cache.hit", true);
            return Ok((cached_workdays, total_count));
        }

        tracing::Span::current().record("cache.hit", false);

        let (workdays, total_count) = self
            .workday_database_repository
            .get_workdays_by_period(driver_id, start_date, end_date, page, limit)
            .await?;
        let workdays_transformed: Vec<Workday> = workdays.iter().map(|w| w.to_workday()).collect();

        self.workday_cache_repository
            .set_workdays_by_period(
                driver_id,
                start_date,
                end_date,
                page,
                limit,
                workdays_transformed.clone(),
                total_count,
            )
            .await?;

        Ok((workdays_transformed, total_count))
    }

    #[tracing::instrument(
        name = "workday_service.create_workday",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %create_workday_request.date,
        )
    )]
    async fn create_workday(
        &self,
        driver_id: Uuid,
        create_workday_request: CreateWorkdayRequest,
        force: bool,
    ) -> Result<WorkdayRow, WorkdayError> {
        let date = create_workday_request.date;
        let documents = self
            .get_generated_document_by_year(driver_id, date.year())
            .await?;
        if documents
            .iter()
            .any(|d| d.month == date.month() && d.generated_at.is_some())
        {
            return Err(WorkdayError::WorkdayDocumentAlreadyGenerated);
        }

        // Reject the request if the driver has already exhausted their workday
        // creation quota for the current window, to prevent abuse.
        let (creation_limit_key, creation_limit_ttl) = self
            .driver_cache_repository
            .get_key_by_type(driver_id, DriverCacheKeyType::WorkdayCreationLimitation);

        if self.get_remaining_workday_creations(driver_id).await? <= 0 {
            return Err(WorkdayError::WorkdayCreationLimitReached);
        }

        let workday = match self
            .workday_database_repository
            .create_workday(driver_id, create_workday_request)
            .await
        {
            Ok(w) => w,
            Err(WorkdayError::WorkdayAlreadyExists) => {
                // The row exists but get_workday_by_date filters out garbage:
                // if it's not visible, the existing workday is in the garbage.
                let in_garbage = matches!(
                    self.workday_database_repository
                        .get_workday_by_date(driver_id, create_workday_request.date)
                        .await,
                    Ok(None)
                );
                if !force {
                    return Err(if in_garbage {
                        WorkdayError::WorkdayGarbageAlreadyExists
                    } else {
                        WorkdayError::WorkdayAlreadyExists
                    });
                }

                // Forced: restore it from the garbage if needed, then overwrite it.
                // ponytail: two queries, not one transaction. If the update fails,
                // the workday is restored with its old values (no data loss).
                if in_garbage {
                    self.workday_database_repository
                        .delete_workday_garbage(driver_id, date)
                        .await?;
                }
                self.workday_database_repository
                    .update_workday(
                        driver_id,
                        UpdateWorkdayRequest {
                            date,
                            start_time: create_workday_request.start_time,
                            end_time: create_workday_request.end_time,
                            rest_time: create_workday_request.rest_time,
                            overnight_rest: create_workday_request.overnight_rest,
                        },
                    )
                    .await?
            }
            Err(_) => return Err(WorkdayError::Internal),
        };

        if let Err(e) = self
            .driver_cache_repository
            .decrement_redis(
                creation_limit_key,
                self.config.workday_creation_limit,
                creation_limit_ttl,
            )
            .await
        {
            error!("Failed to decrement workday creation counter: {}", e);
        }

        if let Err(e) = self
            .workday_cache_repository
            .delete_workdays_by_month(driver_id, workday.date.month() as i32, workday.date.year())
            .await
        {
            error!("Failed to invalidate workday month cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_key(driver_id, "workdays:period")
            .await
        {
            error!("Failed to invalidate workday period cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_documents_by_year(driver_id, workday.date.year())
            .await
        {
            error!("Failed to invalidate documents-by-year cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_document_years(driver_id)
            .await
        {
            error!("Failed to invalidate document years cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_upcoming_documents(driver_id)
            .await
        {
            error!("Failed to invalidate upcoming documents cache: {}", e);
        }

        Ok(workday)
    }

    #[tracing::instrument(
        name = "workday_service.get_workday_creation_limit",
        skip(self),
        fields(driver_id = %driver_id)
    )]
    async fn get_workday_creation_limit(
        &self,
        driver_id: Uuid,
    ) -> Result<WorkdayCreationLimit, WorkdayError> {
        Ok(WorkdayCreationLimit {
            limit: self.config.workday_creation_limit,
            remaining: self.get_remaining_workday_creations(driver_id).await?,
        })
    }

    #[tracing::instrument(
        name = "workday_service.update_workday",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %update_workday_request.date,
        )
    )]
    async fn update_workday(
        &self,
        driver_id: Uuid,
        update_workday_request: UpdateWorkdayRequest,
    ) -> Result<WorkdayRow, WorkdayError> {
        let date = update_workday_request.date;
        let documents = self
            .get_generated_document_by_year(driver_id, date.year())
            .await?;
        if documents
            .iter()
            .any(|d| d.month == date.month() && d.generated_at.is_some())
        {
            return Err(WorkdayError::WorkdayDocumentAlreadyGenerated);
        }

        let workday = self
            .workday_database_repository
            .update_workday(driver_id, update_workday_request)
            .await?;

        if let Err(e) = self
            .workday_cache_repository
            .delete_workdays_by_month(driver_id, workday.date.month() as i32, workday.date.year())
            .await
        {
            error!("Failed to invalidate workday month cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_key(driver_id, "workdays:period")
            .await
        {
            error!("Failed to invalidate workday period cache: {}", e);
        }

        Ok(workday)
    }

    #[tracing::instrument(
        name = "workday_service.delete_workday",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %date,
        )
    )]
    async fn delete_workday(&self, driver_id: Uuid, date: NaiveDate) -> Result<(), WorkdayError> {
        let documents = self
            .get_generated_document_by_year(driver_id, date.year())
            .await?;
        if documents
            .iter()
            .any(|d| d.month == date.month() && d.generated_at.is_some())
        {
            return Err(WorkdayError::WorkdayDocumentAlreadyGenerated);
        }

        self.workday_database_repository
            .delete_workday(driver_id, date)
            .await?;

        if let Err(e) = self
            .workday_cache_repository
            .delete_workdays_by_month(driver_id, date.month() as i32, date.year())
            .await
        {
            error!("Failed to invalidate workday month cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_key(driver_id, "workdays:period")
            .await
        {
            error!("Failed to invalidate workday period cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_documents_by_year(driver_id, date.year())
            .await
        {
            error!("Failed to invalidate documents-by-year cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_document_years(driver_id)
            .await
        {
            error!("Failed to invalidate document years cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_upcoming_documents(driver_id)
            .await
        {
            error!("Failed to invalidate upcoming documents cache: {}", e);
        }

        Ok(())
    }

    #[tracing::instrument(
        name = "workday_service.get_workdays_garbage",
        skip(self),
        fields(
            driver_id = %driver_id,
            page = %page,
            limit = %limit,
        )
    )]
    async fn get_workdays_garbage(
        &self,
        driver_id: Uuid,
        page: u32,
        limit: u32,
    ) -> Result<(Vec<WorkdayGarbageRow>, u32), WorkdayError> {
        self.workday_database_repository
            .get_workdays_garbage(driver_id, page, limit)
            .await
    }

    #[tracing::instrument(
        name = "workday_service.create_workday_garbage",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %date,
        )
    )]
    async fn create_workday_garbage(
        &self,
        driver_id: Uuid,
        date: NaiveDate,
    ) -> Result<WorkdayGarbageRow, WorkdayError> {
        let documents = self
            .get_generated_document_by_year(driver_id, date.year())
            .await?;
        if documents
            .iter()
            .any(|d| d.month == date.month() && d.generated_at.is_some())
        {
            return Err(WorkdayError::WorkdayDocumentAlreadyGenerated);
        }

        let scheduled_deletion_date = chrono::Utc::now().naive_utc().date()
            + chrono::Duration::days(self.config.workday_garbage_retention_days);
        let workday_garbage = self
            .workday_database_repository
            .create_workday_garbage(driver_id, date, scheduled_deletion_date, None)
            .await?;

        if let Err(e) = self
            .workday_cache_repository
            .delete_workdays_by_month(driver_id, date.month() as i32, date.year())
            .await
        {
            error!("Failed to invalidate workday month cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_key(driver_id, "workdays:period")
            .await
        {
            error!("Failed to invalidate workday period cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_documents_by_year(driver_id, date.year())
            .await
        {
            error!("Failed to invalidate documents-by-year cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_document_years(driver_id)
            .await
        {
            error!("Failed to invalidate document years cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_upcoming_documents(driver_id)
            .await
        {
            error!("Failed to invalidate upcoming documents cache: {}", e);
        }

        Ok(workday_garbage)
    }

    #[tracing::instrument(
        name = "workday_service.delete_workday_garbage",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %date,
        )
    )]
    async fn delete_workday_garbage(
        &self,
        driver_id: Uuid,
        date: NaiveDate,
    ) -> Result<(), WorkdayError> {
        let documents = self
            .get_generated_document_by_year(driver_id, date.year())
            .await?;
        if documents
            .iter()
            .any(|d| d.month == date.month() && d.generated_at.is_some())
        {
            return Err(WorkdayError::WorkdayDocumentAlreadyGenerated);
        }

        self.workday_database_repository
            .delete_workday_garbage(driver_id, date)
            .await?;

        if let Err(e) = self
            .workday_cache_repository
            .delete_workdays_by_month(driver_id, date.month() as i32, date.year())
            .await
        {
            error!("Failed to invalidate workday month cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_key(driver_id, "workdays:period")
            .await
        {
            error!("Failed to invalidate workday period cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_documents_by_year(driver_id, date.year())
            .await
        {
            error!("Failed to invalidate documents-by-year cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_document_years(driver_id)
            .await
        {
            error!("Failed to invalidate document years cache: {}", e);
        }
        if let Err(e) = self
            .workday_cache_repository
            .delete_upcoming_documents(driver_id)
            .await
        {
            error!("Failed to invalidate upcoming documents cache: {}", e);
        }

        Ok(())
    }

    #[tracing::instrument(
        name = "workday_service.get_workday_documents",
        skip(self),
        fields(
            driver_id = %driver_id,
            cache.hit = tracing::field::Empty,
        )
    )]
    async fn get_workday_documents(&self, driver_id: Uuid) -> Result<Vec<i32>, WorkdayError> {
        let cached_years = self
            .workday_cache_repository
            .get_document_years(driver_id)
            .await?;

        if let Some(cached_years) = cached_years {
            tracing::Span::current().record("cache.hit", true);
            return Ok(cached_years);
        }

        tracing::Span::current().record("cache.hit", false);

        let workday_years = self
            .workday_database_repository
            .get_workday_years(driver_id)
            .await?;

        let document_years = self
            .workday_database_repository
            .get_workday_document_years(driver_id)
            .await?;

        let mut years: Vec<i32> = workday_years.into_iter().chain(document_years).collect();
        years.sort_unstable();
        years.dedup();

        self.workday_cache_repository
            .set_document_years(driver_id, years.clone())
            .await?;

        Ok(years)
    }

    #[tracing::instrument(
        name = "workday_service.get_generated_document_by_year",
        skip(self),
        fields(
            driver_id = %driver_id,
            year = %year,
            cache.hit = tracing::field::Empty,
        )
    )]
    async fn get_generated_document_by_year(
        &self,
        driver_id: Uuid,
        year: i32,
    ) -> Result<Vec<WorkdayDocumentInformation>, WorkdayError> {
        if let Some(cached) = self
            .workday_cache_repository
            .get_generated_documents_by_year(driver_id, year)
            .await?
        {
            tracing::Span::current().record("cache.hit", true);
            return Ok(cached);
        }

        let documents = self
            .workday_database_repository
            .get_workday_documents_by_year(driver_id, year)
            .await?;

        self.workday_cache_repository
            .set_generated_documents_by_year(driver_id, year, documents.clone())
            .await?;

        Ok(documents)
    }

    #[tracing::instrument(
        name = "workday_service.get_workday_documents_by_year",
        skip(self),
        fields(
            driver_id = %driver_id,
            year = %year,
            cache.hit = tracing::field::Empty,
        )
    )]
    async fn get_workday_documents_by_year(
        &self,
        driver_id: Uuid,
        year: i32,
    ) -> Result<Vec<WorkdayDocumentInformation>, WorkdayError> {
        if let Some(cached) = self
            .workday_cache_repository
            .get_documents_by_year(driver_id, year)
            .await?
        {
            tracing::Span::current().record("cache.hit", true);
            return Ok(cached);
        }

        tracing::Span::current().record("cache.hit", false);

        let documents = self.get_generated_document_by_year(driver_id, year).await?;

        let workday_months = self
            .workday_database_repository
            .get_workday_months_by_year(driver_id, year)
            .await?;

        let document_months: std::collections::HashSet<u32> =
            documents.iter().map(|d| d.month).collect();

        let mut result = documents;
        for month in workday_months {
            if !document_months.contains(&(month as u32)) {
                result.push(WorkdayDocumentInformation {
                    month: month as u32,
                    year: year as u32,
                    generated_at: None,
                });
            }
        }

        result.sort_by_key(|d| d.month);

        self.workday_cache_repository
            .set_documents_by_year(driver_id, year, result.clone())
            .await?;

        Ok(result)
    }

    #[tracing::instrument(
        name = "workday_service.get_workday_document_by_month",
        skip(self),
        fields(
            driver_id = %driver_id,
            month = %month,
            year = %year,
            source = tracing::field::Empty,
        )
    )]
    async fn get_workday_document_by_month(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
    ) -> Result<Option<bytes::Bytes>, WorkdayError> {
        // Check cache:
        //    - None        → cache miss, must query DB
        //    - Some(None)  → cached absence, skip DB entirely
        //    - Some(Some)  → cached record, fetch from S3
        let cached_record = self
            .workday_cache_repository
            .get_workday_document_record(driver_id, month, year)
            .await?;

        let document_record = match cached_record {
            Some(record) => record, // Some(None) = absence, Some(Some(doc)) = hit
            None => {
                let db_record = self
                    .workday_database_repository
                    .get_workday_document_record(driver_id, month, year)
                    .await?;

                let _ = self
                    .workday_cache_repository
                    .set_workday_document_record(driver_id, month, year, db_record.clone())
                    .await;

                db_record
            }
        };

        if let Some(record) = document_record {
            tracing::Span::current().record("source", "s3");

            let pdf = self
                .storage_repository
                .download(&record.s3_file_path)
                .await
                .map_err(|e| {
                    error!(
                        driver_id = %driver_id,
                        month = %month,
                        year = %year,
                        error = ?e,
                        "Failed to download workday document from storage"
                    );
                    WorkdayError::Internal
                })?;

            return Ok(Some(pdf));
        }

        tracing::Span::current().record("source", "grpc");

        // An empty month still yields a (blank) document: callers that must skip
        // empty months (e.g. send_monthly_reports) check workdays themselves.
        let workdays = self.get_workdays_by_month(driver_id, month, year).await?;

        let driver = self
            .driver_database_repository
            .get_driver_by_id(driver_id)
            .await
            .map_err(|e| {
                error!(
                    driver_id = %driver_id,
                    error = ?e,
                    "Failed to fetch driver for document generation"
                );
                WorkdayError::Internal
            })?
            .ok_or_else(|| {
                error!(
                    driver_id = %driver_id,
                    "Driver not found for document generation"
                );
                WorkdayError::Internal
            })?;

        let pdf_opt = self
            .document_external_repository
            .get_workday_documents_by_month(
                driver.firstname,
                driver.lastname,
                driver.language,
                month,
                year,
                workdays,
            )
            .await
            .map_err(|e| {
                error!(
                    driver_id = %driver_id,
                    month = %month,
                    year = %year,
                    error = ?e,
                    "Failed to generate document via external service"
                );
                WorkdayError::Internal
            })?;

        Ok(pdf_opt)
    }

    #[tracing::instrument(
        name = "workday_service.get_upcoming_workday_documents",
        skip(self),
        fields(
            driver_id = %driver_id,
            cache.hit = tracing::field::Empty,
        )
    )]
    async fn get_upcoming_workday_documents(
        &self,
        driver_id: Uuid,
    ) -> Result<Vec<UpcomingWorkdayDocument>, WorkdayError> {
        // The generate-documents job runs on the 1st of each month.
        let today = Utc::now().date_naive();
        let next_run = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
            .expect("first day of month is always valid")
            + Months::new(1);
        let before =
            document_generation_cutoff(next_run, self.config.document_generation_months_ago);

        if let Some(cached) = self
            .workday_cache_repository
            .get_upcoming_documents(driver_id, before)
            .await?
        {
            tracing::Span::current().record("cache.hit", true);
            return Ok(cached);
        }

        tracing::Span::current().record("cache.hit", false);

        let documents: Vec<UpcomingWorkdayDocument> = self
            .workday_database_repository
            .get_pending_document_months(
                before,
                document_generation_account_cutoff(next_run),
                Some(driver_id),
            )
            .await?
            .into_iter()
            .map(|(_, month, year)| UpcomingWorkdayDocument { month, year })
            .collect();

        self.workday_cache_repository
            .set_upcoming_documents(driver_id, before, documents.clone())
            .await?;

        Ok(documents)
    }
    #[tracing::instrument(
        name = "workday_service.get_workday_archive_by_month",
        skip(self),
        fields(
            driver_id = %driver_id,
            month = %month,
            year = %year,
            source = tracing::field::Empty,
        )
    )]
    async fn get_workday_archive_by_month(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
    ) -> Result<Option<bytes::Bytes>, WorkdayError> {
        if let Some(path) = self
            .workday_database_repository
            .get_workday_archive_s3_path(driver_id, month, year)
            .await?
        {
            tracing::Span::current().record("source", "s3");

            let csv = self.storage_repository.download(&path).await.map_err(|e| {
                error!(
                    driver_id = %driver_id,
                    month = %month,
                    year = %year,
                    error = ?e,
                    "Failed to download workday archive from storage"
                );
                WorkdayError::Internal
            })?;
            return Ok(Some(csv));
        }

        tracing::Span::current().record("source", "db");

        let workdays = self.get_workdays_by_month(driver_id, month, year).await?;
        if workdays.is_empty() {
            return Ok(None);
        }

        Ok(Some(workdays_to_csv(&workdays).into()))
    }
}
