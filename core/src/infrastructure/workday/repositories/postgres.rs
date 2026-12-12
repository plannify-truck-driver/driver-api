use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;
use tracing::error;
use uuid::Uuid;

use crate::{
    domain::workday::{
        entities::{
            CreateWorkdayRequest, DocumentRow, UpdateWorkdayRequest, WorkdayDocument,
            WorkdayDocumentInformation, WorkdayDocumentRow, WorkdayGarbageRow, WorkdayRow,
        },
        port::WorkdayDatabaseRepository,
    },
    infrastructure::workday::repositories::error::WorkdayError,
};

#[derive(Clone)]
pub struct PostgresWorkdayRepository {
    pool: PgPool,
}

impl PostgresWorkdayRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl WorkdayDatabaseRepository for PostgresWorkdayRepository {
    #[tracing::instrument(
        name = "db.workdays.get_workday_by_date",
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
    ) -> Result<Option<WorkdayRow>, WorkdayError> {
        sqlx::query_as!(
            WorkdayRow,
            r#"
            SELECT *
            FROM workdays
            WHERE date = $1
            AND fk_driver_id = $2
            AND date NOT IN (
                SELECT workday_date FROM workday_garbage
                WHERE fk_driver_id = $2
            )
            "#,
            date,
            driver_id
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday by date: {:?}", e);
            WorkdayError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.workdays.get_workdays_by_month",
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
    ) -> Result<Vec<WorkdayRow>, WorkdayError> {
        sqlx::query_as!(
            WorkdayRow,
            r#"
            SELECT *
            FROM workdays
            WHERE EXTRACT(MONTH FROM date)::INTEGER = $1
            AND EXTRACT(YEAR FROM date)::INTEGER = $2
            AND fk_driver_id = $3
            AND date NOT IN (
                SELECT workday_date FROM workday_garbage
                WHERE fk_driver_id = $3
            )
            ORDER BY date ASC
            "#,
            month,
            year,
            driver_id
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workdays by month: {:?}", e);
            WorkdayError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.workdays.get_workdays_by_period",
        skip(self),
        fields(
            driver_id = %driver_id,
            start_date = %start_date,
            end_date = %end_date,
        )
    )]
    async fn get_workdays_by_period(
        &self,
        driver_id: Uuid,
        start_date: NaiveDate,
        end_date: NaiveDate,
        page: u32,
        limit: u32,
    ) -> Result<(Vec<WorkdayRow>, u32), WorkdayError> {
        let total_count_record = sqlx::query!(
            r#"
            SELECT COUNT(*) as count
            FROM workdays
            WHERE date BETWEEN $1 AND $2
            AND fk_driver_id = $3
            AND date NOT IN (
                SELECT workday_date FROM workday_garbage
                WHERE fk_driver_id = $3
            )
            "#,
            start_date,
            end_date,
            driver_id
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to count workdays by period: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        let workdays = sqlx::query_as!(
            WorkdayRow,
            r#"
            SELECT *
            FROM workdays
            WHERE date BETWEEN $1 AND $2
            AND fk_driver_id = $3
            AND date NOT IN (
                SELECT workday_date FROM workday_garbage
                WHERE fk_driver_id = $3
            )
            ORDER BY date ASC
            LIMIT $4 OFFSET $5
            "#,
            start_date,
            end_date,
            driver_id,
            limit as i64,
            ((page - 1) * limit) as i64,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workdays by period: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok((workdays, total_count_record.count.unwrap_or(0) as u32))
    }

    #[tracing::instrument(
        name = "db.workdays.get_workday_years",
        skip(self),
        fields(
            driver_id = %driver_id,
        )
    )]
    async fn get_workday_years(&self, driver_id: Uuid) -> Result<Vec<i32>, WorkdayError> {
        let records = sqlx::query_as::<_, (Option<i32>,)>(
            r#"
            SELECT EXTRACT(YEAR FROM date)::INTEGER as year
            FROM workdays
            WHERE fk_driver_id = $1
            AND date NOT IN (
                SELECT workday_date FROM workday_garbage
                WHERE fk_driver_id = $1
            )
            GROUP BY year
            "#,
        )
        .bind(driver_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday years: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(records.into_iter().filter_map(|r| r.0).collect())
    }

    #[tracing::instrument(
        name = "db.workdays.get_workday_months_by_year",
        skip(self),
        fields(
            driver_id = %driver_id,
            year = %year,
        )
    )]
    async fn get_workday_months_by_year(
        &self,
        driver_id: Uuid,
        year: i32,
    ) -> Result<Vec<i32>, WorkdayError> {
        let records = sqlx::query!(
            r#"
            SELECT EXTRACT(MONTH FROM date)::INTEGER as month
            FROM workdays
            WHERE fk_driver_id = $1
            AND EXTRACT(YEAR FROM date)::INTEGER = $2
            AND date NOT IN (
                SELECT workday_date FROM workday_garbage
                WHERE fk_driver_id = $1
            )
            GROUP BY month
            "#,
            driver_id,
            year
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday months by year: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(records.into_iter().filter_map(|r| r.month).collect())
    }

    #[tracing::instrument(
        name = "db.workdays.create_workday",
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
    ) -> Result<WorkdayRow, WorkdayError> {
        sqlx::query_as!(
            WorkdayRow,
            r#"
            INSERT INTO workdays (date, fk_driver_id, start_time, end_time, rest_time, overnight_rest)
            VALUES ($1, $2, $3, $4, $5, $6)
            RETURNING *
            "#,
            create_workday_request.date,
            driver_id,
            create_workday_request.start_time,
            create_workday_request.end_time,
            create_workday_request.rest_time,
            create_workday_request.overnight_rest,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if e.as_database_error()
                .and_then(|db_err| db_err.code().map(|code| code == "23505"))
                .unwrap_or(false)
            {
                return WorkdayError::WorkdayAlreadyExists;
            }

            error!("Failed to create workday: {:?}", e);
            WorkdayError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.workdays.update_workday",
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
        sqlx::query_as!(
            WorkdayRow,
            r#"
            UPDATE workdays
            SET start_time = $1, end_time = $2, rest_time = $3, overnight_rest = $4
            WHERE date = $5
            AND fk_driver_id = $6
            RETURNING *
            "#,
            update_workday_request.start_time,
            update_workday_request.end_time,
            update_workday_request.rest_time,
            update_workday_request.overnight_rest,
            update_workday_request.date,
            driver_id
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if matches!(e, sqlx::Error::RowNotFound) {
                return WorkdayError::WorkdayNotFound;
            }

            error!("Failed to update workday: {:?}", e);
            WorkdayError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.workdays.delete_workday",
        skip(self),
        fields(
            driver_id = %driver_id,
            date = %date,
        )
    )]
    async fn delete_workday(&self, driver_id: Uuid, date: NaiveDate) -> Result<(), WorkdayError> {
        let result = sqlx::query!(
            r#"
            DELETE FROM workdays
            WHERE date = $1
            AND fk_driver_id = $2
            "#,
            date,
            driver_id
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            if matches!(e, sqlx::Error::RowNotFound) {
                return WorkdayError::WorkdayNotFound;
            }

            error!("Failed to delete workday: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        if result.rows_affected() == 0 {
            return Err(WorkdayError::WorkdayNotFound);
        }

        Ok(())
    }

    #[tracing::instrument(
        name = "db.workdays.get_workdays_garbage",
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
        let total_count_record = sqlx::query!(
            r#"
            SELECT COUNT(*) as count
            FROM workday_garbage
            WHERE fk_driver_id = $1
            "#,
            driver_id
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to count workdays garbage: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        let rows = sqlx::query_as!(
            WorkdayGarbageRow,
            r#"
            SELECT *
            FROM workday_garbage
            WHERE fk_driver_id = $1
            ORDER BY workday_date ASC
            LIMIT $2 OFFSET $3
            "#,
            driver_id,
            limit as i64,
            ((page - 1) * limit) as i64,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workdays garbage: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok((rows, total_count_record.count.unwrap_or(0) as u32))
    }

    #[tracing::instrument(
        name = "db.workdays.create_workday_garbage",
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
        scheduled_deletion_date: NaiveDate,
        created_at: Option<DateTime<Utc>>,
    ) -> Result<WorkdayGarbageRow, WorkdayError> {
        sqlx::query_as!(
            WorkdayGarbageRow,
            r#"
            INSERT INTO workday_garbage (workday_date, fk_driver_id, created_at, scheduled_deletion_date)
            VALUES ($1, $2, $3, $4)
            RETURNING *
            "#,
            date,
            driver_id,
            created_at.unwrap_or_else(Utc::now),
            scheduled_deletion_date,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            let db_err = e.as_database_error();

            if db_err.and_then(|db_err| db_err.code().map(|code| code == "23503")).unwrap_or(false) {
                return WorkdayError::WorkdayNotFound;
            }
            if db_err.and_then(|db_err| db_err.code().map(|code| code == "23505"))
                .unwrap_or(false)
            {
                return WorkdayError::WorkdayGarbageAlreadyExists;
            }

            error!("Failed to create workday garbage: {:?}", e);
            WorkdayError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.workdays.delete_workday_garbage",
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
        let result = sqlx::query!(
            r#"
            DELETE FROM workday_garbage
            WHERE workday_date = $1
            AND fk_driver_id = $2
            "#,
            date,
            driver_id
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to delete workday garbage: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        if result.rows_affected() == 0 {
            return Err(WorkdayError::WorkdayGarbageNotFound);
        }

        Ok(())
    }

    #[tracing::instrument(name = "db.workdays.delete_definitly_workday_garbage", skip(self))]
    async fn delete_definitly_workday_garbage(&self) -> Result<u32, WorkdayError> {
        // Match on (date, driver): a garbage entry must only delete its own driver's workday.
        let result = sqlx::query(
            r#"
            DELETE FROM workdays w
            USING workday_garbage wg
            WHERE w.date = wg.workday_date
            AND w.fk_driver_id = wg.fk_driver_id
            AND wg.scheduled_deletion_date <= CURRENT_DATE
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to delete definitly workday garbage: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(result.rows_affected() as u32)
    }

    #[tracing::instrument(
        name = "db.workdays.get_workday_document_years",
        skip(self),
        fields(
            driver_id = %driver_id,
        )
    )]
    async fn get_workday_document_years(&self, driver_id: Uuid) -> Result<Vec<i32>, WorkdayError> {
        let records = sqlx::query!(
            r#"
            SELECT DISTINCT year
            FROM workday_documents
            WHERE fk_driver_id = $1
            ORDER BY year ASC
            "#,
            driver_id
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday document years: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(records.into_iter().map(|r| r.year).collect())
    }

    #[tracing::instrument(
        name = "db.workdays.get_workday_documents_by_year",
        skip(self),
        fields(
            driver_id = %driver_id,
            year = %year,
        )
    )]
    async fn get_workday_documents_by_year(
        &self,
        driver_id: Uuid,
        year: i32,
    ) -> Result<Vec<WorkdayDocumentInformation>, WorkdayError> {
        let records = sqlx::query!(
            r#"
            SELECT wd.month, wd.year, d.created_at as "generated_at?"
            FROM workday_documents wd
            LEFT JOIN documents d ON wd.fk_document_id = d.pk_document_id
            WHERE wd.fk_driver_id = $1 AND wd.year = $2
            "#,
            driver_id,
            year
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday documents by year: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(records
            .into_iter()
            .map(|r| WorkdayDocumentInformation {
                month: r.month as u32,
                year: r.year as u32,
                generated_at: r.generated_at,
            })
            .collect())
    }

    #[tracing::instrument(
        name = "db.workdays.create_workday_document",
        skip(self),
        fields(driver_id = %driver_id, month = %month, year = %year)
    )]
    async fn create_workday_document(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
        s3_file_path: String,
        file_name: String,
    ) -> Result<WorkdayDocument, WorkdayError> {
        let document_id = Uuid::new_v4();

        let document = sqlx::query_as::<_, DocumentRow>(
            r#"
            INSERT INTO documents (pk_document_id, s3_file_path, file_name, created_at)
            VALUES ($1, $2, $3, NOW())
            RETURNING *
            "#,
        )
        .bind(document_id)
        .bind(&s3_file_path)
        .bind(&file_name)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to insert document: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        sqlx::query(
            r#"
            INSERT INTO workday_documents (fk_driver_id, month, year, fk_document_id)
            VALUES ($1, $2, $3, $4)
            "#,
        )
        .bind(driver_id)
        .bind(month)
        .bind(year)
        .bind(document_id)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to insert workday_document record: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(WorkdayDocument {
            fk_driver_id: driver_id,
            month,
            year,
            s3_file_path: document.s3_file_path,
            file_name: document.file_name,
            created_at: document.created_at,
        })
    }

    #[tracing::instrument(
        name = "db.workdays.get_pending_document_months",
        skip(self),
        fields(before = %before, drivers_created_before = %drivers_created_before, driver_id = ?driver_id)
    )]
    async fn get_pending_document_months(
        &self,
        before: NaiveDate,
        drivers_created_before: NaiveDate,
        driver_id: Option<Uuid>,
    ) -> Result<Vec<(Uuid, i32, i32)>, WorkdayError> {
        let records = sqlx::query_as::<_, (Uuid, i32, i32)>(
            r#"
            SELECT DISTINCT
                w.fk_driver_id,
                EXTRACT(MONTH FROM w.date)::INTEGER AS month,
                EXTRACT(YEAR FROM w.date)::INTEGER AS year
            FROM workdays w
            WHERE w.date < $1
            AND ($2::UUID IS NULL OR w.fk_driver_id = $2)
            AND EXISTS (
                SELECT 1 FROM drivers d
                WHERE d.pk_driver_id = w.fk_driver_id
                AND d.created_at < $3::DATE
            )
            AND w.date NOT IN (
                SELECT wg.workday_date FROM workday_garbage wg
                WHERE wg.fk_driver_id = w.fk_driver_id
            )
            AND NOT EXISTS (
                SELECT 1 FROM workday_documents wd
                WHERE wd.fk_driver_id = w.fk_driver_id
                AND wd.month = EXTRACT(MONTH FROM w.date)::INTEGER
                AND wd.year = EXTRACT(YEAR FROM w.date)::INTEGER
            )
            ORDER BY year ASC, month ASC
            "#,
        )
        .bind(before)
        .bind(driver_id)
        .bind(drivers_created_before)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get pending document months: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(records)
    }

    #[tracing::instrument(
        name = "db.workdays.get_workday_document_record",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT",
            driver_id = %driver_id,
            month = %month,
            year = %year,
        )
    )]
    async fn get_workday_document_record(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
    ) -> Result<Option<WorkdayDocument>, WorkdayError> {
        let workday_document = sqlx::query_as::<_, WorkdayDocumentRow>(
            "SELECT fk_driver_id, month, year, fk_document_id
             FROM workday_documents
             WHERE fk_driver_id = $1 AND month = $2 AND year = $3",
        )
        .bind(driver_id)
        .bind(month)
        .bind(year)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday document record: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        let workday_document = match workday_document {
            Some(doc) => doc,
            None => return Ok(None),
        };

        let document = sqlx::query_as::<_, DocumentRow>(
            "SELECT pk_document_id, s3_file_path, file_name, created_at
             FROM documents
             WHERE pk_document_id = $1",
        )
        .bind(workday_document.fk_document_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!(
                "Failed to get document for workday document record: {:?}",
                e
            );
            WorkdayError::DatabaseError
        })?;

        Ok(Some(WorkdayDocument {
            fk_driver_id: workday_document.fk_driver_id,
            month: workday_document.month,
            year: workday_document.year,
            s3_file_path: document.s3_file_path,
            file_name: document.file_name,
            created_at: document.created_at,
        }))
    }

    #[tracing::instrument(
        name = "db.workdays.get_all_document_s3_paths",
        skip(self),
        fields(db.system = "postgresql", db.operation = "SELECT")
    )]
    async fn get_all_document_s3_paths(&self) -> Result<Vec<String>, WorkdayError> {
        let rows = sqlx::query_as::<_, (String,)>(r#"SELECT s3_file_path FROM documents"#)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| {
                error!("Failed to get all document s3 paths: {:?}", e);
                WorkdayError::DatabaseError
            })?;

        Ok(rows.into_iter().map(|(path,)| path).collect())
    }

    #[tracing::instrument(
        name = "db.workdays.get_document_s3_paths_batch",
        skip(self),
        fields(db.system = "postgresql", db.operation = "SELECT", after = ?after, limit = %limit)
    )]
    async fn get_document_s3_paths_batch(
        &self,
        after: Option<&str>,
        limit: i64,
    ) -> Result<Vec<String>, WorkdayError> {
        let rows = sqlx::query_as::<_, (String,)>(
            r#"
            SELECT s3_file_path
            FROM documents
            WHERE ($1::TEXT IS NULL OR s3_file_path > $1)
            ORDER BY s3_file_path ASC
            LIMIT $2
            "#,
        )
        .bind(after)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get document s3 paths batch: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(rows.into_iter().map(|(path,)| path).collect())
    }

    #[tracing::instrument(
        name = "db.workdays.delete_document_by_s3_path",
        skip(self),
        fields(db.system = "postgresql", db.operation = "DELETE", s3_file_path = %s3_file_path)
    )]
    async fn delete_document_by_s3_path(&self, s3_file_path: &str) -> Result<(), WorkdayError> {
        sqlx::query!(
            r#"DELETE FROM documents WHERE s3_file_path = $1"#,
            s3_file_path
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to delete document by s3_file_path: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(())
    }
    #[tracing::instrument(
        name = "db.workdays.get_archivable_months",
        skip(self),
        fields(db.system = "postgresql", db.operation = "SELECT", before = %before)
    )]
    async fn get_archivable_months(
        &self,
        before: NaiveDate,
    ) -> Result<Vec<(Uuid, i32, i32)>, WorkdayError> {
        sqlx::query_as::<_, (Uuid, i32, i32)>(
            r#"
            SELECT wd.fk_driver_id, wd.month, wd.year
            FROM workday_documents wd
            WHERE wd.fk_archive_document_id IS NULL
            AND MAKE_DATE(wd.year, wd.month, 1) < $1
            AND EXISTS (
                SELECT 1 FROM workdays w
                WHERE w.fk_driver_id = wd.fk_driver_id
                AND w.date >= MAKE_DATE(wd.year, wd.month, 1)
                AND w.date < MAKE_DATE(wd.year, wd.month, 1) + INTERVAL '1 month'
            )
            ORDER BY wd.year ASC, wd.month ASC
            "#,
        )
        .bind(before)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get archivable months: {:?}", e);
            WorkdayError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.workdays.archive_workday_month",
        skip(self),
        fields(db.system = "postgresql", driver_id = %driver_id, month = %month, year = %year)
    )]
    async fn archive_workday_month(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
        s3_file_path: String,
        file_name: String,
    ) -> Result<u64, WorkdayError> {
        let db_err = |step: &'static str| {
            move |e: sqlx::Error| {
                error!("Failed to archive workday month ({}): {:?}", step, e);
                WorkdayError::DatabaseError
            }
        };

        let mut tx = self.pool.begin().await.map_err(db_err("begin"))?;

        let (document_id,) = sqlx::query_as::<_, (Uuid,)>(
            r#"
            INSERT INTO documents (pk_document_id, s3_file_path, file_name, created_at)
            VALUES ($1, $2, $3, NOW())
            RETURNING pk_document_id
            "#,
        )
        .bind(Uuid::new_v4())
        .bind(&s3_file_path)
        .bind(&file_name)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err("insert document"))?;

        let linked = sqlx::query(
            r#"
            UPDATE workday_documents SET fk_archive_document_id = $4
            WHERE fk_driver_id = $1 AND month = $2 AND year = $3
            AND fk_archive_document_id IS NULL
            "#,
        )
        .bind(driver_id)
        .bind(month)
        .bind(year)
        .bind(document_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err("link archive"))?;

        // No PDF for this month, or already archived by a concurrent run:
        // dropping the transaction rolls everything back.
        if linked.rows_affected() == 0 {
            error!(
                "Workday month has no document to attach the archive to, or is already archived"
            );
            return Err(WorkdayError::DatabaseError);
        }

        // workday_garbage rows go with their workday (ON DELETE CASCADE)
        let deleted = sqlx::query(
            r#"
            DELETE FROM workdays
            WHERE fk_driver_id = $1
            AND date >= MAKE_DATE($3, $2, 1)
            AND date < MAKE_DATE($3, $2, 1) + INTERVAL '1 month'
            "#,
        )
        .bind(driver_id)
        .bind(month)
        .bind(year)
        .execute(&mut *tx)
        .await
        .map_err(db_err("delete workdays"))?;

        tx.commit().await.map_err(db_err("commit"))?;

        Ok(deleted.rows_affected())
    }

    #[tracing::instrument(
        name = "db.workdays.get_workday_archive_s3_path",
        skip(self),
        fields(db.system = "postgresql", db.operation = "SELECT", driver_id = %driver_id, month = %month, year = %year)
    )]
    async fn get_workday_archive_s3_path(
        &self,
        driver_id: Uuid,
        month: i32,
        year: i32,
    ) -> Result<Option<String>, WorkdayError> {
        let row = sqlx::query_as::<_, (String,)>(
            r#"
            SELECT d.s3_file_path
            FROM workday_documents wd
            JOIN documents d ON d.pk_document_id = wd.fk_archive_document_id
            WHERE wd.fk_driver_id = $1 AND wd.month = $2 AND wd.year = $3
            "#,
        )
        .bind(driver_id)
        .bind(month)
        .bind(year)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get workday archive s3 path: {:?}", e);
            WorkdayError::DatabaseError
        })?;

        Ok(row.map(|(path,)| path))
    }
}
