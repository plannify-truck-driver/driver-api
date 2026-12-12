use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    domain::driver::{
        entities::{
            CreateDriverRequest, DriverLimitationRow, DriverRestPeriod, DriverRow,
            DriverSuspensionRow, EntityType,
        },
        port::DriverDatabaseRepository,
    },
    infrastructure::driver::repositories::error::DriverError,
};
use tracing::error;

#[derive(Clone)]
pub struct PostgresDriverRepository {
    pool: PgPool,
}

impl PostgresDriverRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl DriverDatabaseRepository for PostgresDriverRepository {
    #[tracing::instrument(
        name = "db.drivers.get_number_of_drivers",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT COUNT",
        )
    )]
    async fn get_number_of_drivers(&self) -> Result<i64, DriverError> {
        sqlx::query!(
            r#"
            SELECT COUNT(*) as "count!"
            FROM drivers
            "#
        )
        .fetch_one(&self.pool)
        .await
        .map(|row| row.count)
        .map_err(|e| {
            error!("Failed to get number of drivers: {:?}", e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.get_driver_by_id",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT",
            driver_id = %driver_id,
        )
    )]
    async fn get_driver_by_id(&self, driver_id: Uuid) -> Result<Option<DriverRow>, DriverError> {
        sqlx::query_as!(
            DriverRow,
            r#"
            SELECT *
            FROM drivers
            WHERE pk_driver_id = $1
            "#,
            driver_id,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            error!("Driver not found by ID ({}): {:?}", driver_id, e);
            DriverError::DriverNotFound
        })
    }

    #[tracing::instrument(
        name = "db.drivers.get_driver_by_email",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT",
            email = %email,
        )
    )]
    async fn get_driver_by_email(&self, email: String) -> Result<DriverRow, DriverError> {
        sqlx::query_as!(
            DriverRow,
            r#"
            SELECT *
            FROM drivers
            WHERE email = $1
            "#,
            email,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!("Driver not found by email ({}): {:?}", email, e);
            DriverError::DriverNotFound
        })
    }

    #[tracing::instrument(
        name = "db.drivers.create_driver",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "INSERT",
            email = %create_request.email,
        )
    )]
    async fn create_driver(
        &self,
        create_request: CreateDriverRequest,
    ) -> Result<DriverRow, DriverError> {
        sqlx::query_as!(
            DriverRow,
            r#"
            INSERT INTO drivers (firstname, lastname, gender, email, password_hash, language, mail_preferences)
            VALUES (
                $1, $2, $3, $4, $5, $6,
                (SELECT COALESCE(SUM(POWER(2, pk_driver_mail_type_id - 1))::integer, 0) FROM driver_mail_types)
            )
            RETURNING *
            "#,
            create_request.firstname,
            create_request.lastname,
            create_request.gender,
            create_request.email,
            create_request.password,
            create_request.language.to_string(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!(
                "Failed to create driver with email: {}: {:?}",
                create_request.email, e
            );
            DriverError::DriverAlreadyExists
        })
    }

    #[tracing::instrument(
        name = "db.drivers.update_driver",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "UPDATE",
            driver_id = %driver.pk_driver_id,
        )
    )]
    async fn update_driver(&self, driver: DriverRow) -> Result<DriverRow, DriverError> {
        sqlx::query_as!(
            DriverRow,
            r#"
            UPDATE drivers
            SET firstname = $1,
                lastname = $2,
                gender = $3,
                email = $4,
                password_hash = $5,
                phone_number = $6,
                allow_request_professional_agreement = $7,
                language = $8,
                rest_json = $9,
                mail_preferences = $10,
                verified_at = $11,
                last_login_at = $12,
                deactivated_at = $13
            WHERE pk_driver_id = $14
            RETURNING *
            "#,
            driver.firstname,
            driver.lastname,
            driver.gender,
            driver.email,
            driver.password_hash,
            driver.phone_number,
            driver.allow_request_professional_agreement,
            driver.language,
            driver.rest_json,
            driver.mail_preferences,
            driver.verified_at,
            driver.last_login_at,
            driver.deactivated_at,
            driver.pk_driver_id
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if let sqlx::Error::RowNotFound = e {
                return DriverError::DriverNotFound;
            }
            if e.as_database_error()
                .and_then(|db| db.code())
                .map(|c| c == "23505")
                .unwrap_or(false)
            {
                return DriverError::DriverAlreadyExists;
            }
            error!("Failed to update driver {}: {:?}", driver.pk_driver_id, e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.delete_driver",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "DELETE",
            driver_id = %driver_id,
        )
    )]
    async fn delete_driver(&self, driver_id: Uuid) -> Result<(), DriverError> {
        let result = sqlx::query!(
            r#"
            DELETE FROM drivers
            WHERE pk_driver_id = $1
            "#,
            driver_id,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            let db_err = e.as_database_error();

            if db_err
                .and_then(|db_err| db_err.code().map(|code| code == "23503"))
                .unwrap_or(false)
            {
                DriverError::DriverNotFound
            } else {
                error!("Failed to delete driver {}: {:?}", driver_id, e);
                DriverError::DatabaseError
            }
        })?;

        if result.rows_affected() == 0 {
            error!(
                "Driver not found when trying to delete with ID: {}",
                driver_id
            );
            Err(DriverError::DriverNotFound)
        } else {
            Ok(())
        }
    }

    #[tracing::instrument(
        name = "db.drivers.get_actual_driver_limitation",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT",
        )
    )]
    async fn get_actual_driver_limitation(
        &self,
    ) -> Result<Option<DriverLimitationRow>, DriverError> {
        sqlx::query_as!(
            DriverLimitationRow,
            r#"
            SELECT pk_maximum_entity_limit_id, entity_type as "entity_type: _", maximum_limit, fk_created_administrator_id, start_at, end_at, created_at
            FROM maximum_entity_limits
            WHERE entity_type::text = 'DRIVER'
            AND start_at <= $1
            AND (end_at IS NULL OR end_at > $1)
            ORDER BY start_at DESC
            LIMIT 1
            "#,
            chrono::Utc::now(),
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get actual driver limitation: {:?}", e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.create_driver_limitation",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "INSERT",
        )
    )]
    async fn create_driver_limitation(
        &self,
        limitation: DriverLimitationRow,
    ) -> Result<DriverLimitationRow, DriverError> {
        error!("Creating driver limitation");

        sqlx::query_as!(
            DriverLimitationRow,
            r#"
            INSERT INTO maximum_entity_limits (entity_type, maximum_limit, fk_created_administrator_id, start_at, end_at, created_at)
            VALUES ($1::entity_type, $2, $3, $4, $5, $6)
            RETURNING pk_maximum_entity_limit_id, entity_type as "entity_type: EntityType", maximum_limit, fk_created_administrator_id, start_at, end_at, created_at
            "#,
            limitation.entity_type as EntityType,
            limitation.maximum_limit,
            limitation.fk_created_administrator_id,
            limitation.start_at,
            limitation.end_at,
            limitation.created_at,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            eprintln!("Error creating driver limitation: {:?}", e);
            error!("Failed to create driver limitation: {:?}", e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.delete_driver_limitation",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "DELETE",
        )
    )]
    async fn delete_driver_limitation(&self, limitation_id: i32) -> Result<(), DriverError> {
        error!("Deleting driver limitation");

        let result = sqlx::query!(
            r#"
            DELETE FROM maximum_entity_limits
            WHERE pk_maximum_entity_limit_id = $1
            "#,
            limitation_id,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!(
                "Failed to delete driver limitation {}: {:?}",
                limitation_id, e
            );
            DriverError::DatabaseError
        })?;

        if result.rows_affected() == 0 {
            error!(
                "Driver limitation not found when trying to delete with ID: {}",
                limitation_id
            );
            Err(DriverError::DriverLimitationNotFound)
        } else {
            Ok(())
        }
    }

    #[tracing::instrument(
        name = "db.drivers.get_current_driver_suspension",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT",
            driver_id = %driver_id,
        )
    )]
    async fn get_current_driver_suspension(
        &self,
        driver_id: Uuid,
    ) -> Result<Option<DriverSuspensionRow>, DriverError> {
        sqlx::query_as!(
            DriverSuspensionRow,
            r#"
            SELECT pk_driver_suspension_id, fk_driver_id, fk_created_administrator_id, can_access_restricted_space, driver_message, title, description, start_at, end_at, created_at
            FROM driver_suspensions
            WHERE fk_driver_id = $1
            AND start_at <= $2
            AND (end_at IS NULL OR end_at > $2)
            LIMIT 1
            "#,
            driver_id,
            chrono::Utc::now(),
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get current driver suspension: {:?}", e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.create_driver_suspension",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "INSERT",
        )
    )]
    async fn create_driver_suspension(
        &self,
        suspension: DriverSuspensionRow,
    ) -> Result<DriverSuspensionRow, DriverError> {
        error!("Creating driver suspension");
        sqlx::query_as!(
            DriverSuspensionRow,
            r#"
            INSERT INTO driver_suspensions (fk_driver_id, fk_created_administrator_id, can_access_restricted_space, driver_message, title, description, start_at, end_at, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            RETURNING pk_driver_suspension_id, fk_driver_id, fk_created_administrator_id, can_access_restricted_space, driver_message, title, description, start_at, end_at, created_at
            "#,
            suspension.fk_driver_id,
            suspension.fk_created_administrator_id,
            suspension.can_access_restricted_space,
            suspension.driver_message,
            suspension.title,
            suspension.description,
            suspension.start_at,
            suspension.end_at,
            suspension.created_at,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to create driver suspension: {:?}", e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.delete_driver_suspension",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "DELETE",
            suspension_id = %suspension_id,
        )
    )]
    async fn delete_driver_suspension(&self, suspension_id: i32) -> Result<(), DriverError> {
        error!("Deleting driver suspension with ID: {}", suspension_id);
        let result = sqlx::query!(
            r#"
            DELETE FROM driver_suspensions
            WHERE pk_driver_suspension_id = $1
            "#,
            suspension_id,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!(
                "Failed to delete driver suspension {}: {:?}",
                suspension_id, e
            );
            DriverError::DatabaseError
        })?;

        if result.rows_affected() == 0 {
            error!(
                "Driver suspension not found when trying to delete with ID: {}",
                suspension_id
            );
            Err(DriverError::DriverSuspensionNotFound)
        } else {
            Ok(())
        }
    }

    #[tracing::instrument(
        name = "db.drivers.get_driver_rest_periods",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "SELECT",
            driver_id = %driver_id,
        )
    )]
    async fn get_driver_rest_periods(
        &self,
        driver_id: Uuid,
    ) -> Result<Vec<DriverRestPeriod>, DriverError> {
        let driver = self.get_driver_by_id(driver_id).await?;

        let driver = driver.ok_or(DriverError::DriverNotFound)?;

        if let Some(rest_json) = driver.rest_json {
            let rest_periods: Vec<DriverRestPeriod> =
                serde_json::from_value(rest_json).map_err(|e| {
                    error!("Failed to parse driver rest periods JSON: {:?}", e);
                    DriverError::DatabaseError
                })?;
            Ok(rest_periods)
        } else {
            Ok(vec![])
        }
    }

    #[tracing::instrument(
        name = "db.drivers.set_driver_rest_periods",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "UPDATE",
            driver_id = %driver_id,
        )
    )]
    async fn set_driver_rest_periods(
        &self,
        driver_id: Uuid,
        rest_periods: Vec<DriverRestPeriod>,
    ) -> Result<(), DriverError> {
        let rest_json = serde_json::to_value(&rest_periods).map_err(|e| {
            error!("Failed to serialize driver rest periods to JSON: {:?}", e);
            DriverError::DatabaseError
        })?;

        sqlx::query!(
            r#"
            UPDATE drivers
            SET rest_json = $1
            WHERE pk_driver_id = $2
            "#,
            rest_json,
            driver_id,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to set driver rest periods: {:?}", e);
            DriverError::DatabaseError
        })?;

        Ok(())
    }

    #[tracing::instrument(
        name = "db.drivers.delete_driver_rest_periods",
        skip(self),
        fields(
            db.system = "postgresql",
            db.operation = "UPDATE",
            driver_id = %driver_id,
        )
    )]
    async fn delete_driver_rest_periods(&self, driver_id: Uuid) -> Result<(), DriverError> {
        sqlx::query!(
            r#"
            UPDATE drivers
            SET rest_json = NULL
            WHERE pk_driver_id = $1
            "#,
            driver_id,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to delete driver rest periods: {:?}", e);
            DriverError::DatabaseError
        })?;

        Ok(())
    }

    #[tracing::instrument(
        name = "db.drivers.get_drivers_with_monthly_report_preference",
        skip(self),
        fields(db.system = "postgresql", db.operation = "SELECT")
    )]
    async fn get_drivers_with_monthly_report_preference(
        &self,
    ) -> Result<Vec<DriverRow>, DriverError> {
        sqlx::query_as!(
            DriverRow,
            r#"
            SELECT *
            FROM drivers
            WHERE (mail_preferences & 8) != 0
            AND deactivated_at IS NULL
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!(
                "Failed to get drivers with monthly report preference: {:?}",
                e
            );
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.get_drivers_to_delete",
        skip(self),
        fields(db.system = "postgresql", db.operation = "SELECT")
    )]
    async fn get_drivers_to_delete(&self) -> Result<Vec<DriverRow>, DriverError> {
        sqlx::query_as!(
            DriverRow,
            r#"
            SELECT *
            FROM drivers
            WHERE deactivated_at IS NOT NULL
            AND deactivated_at <= NOW()
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!("Failed to get drivers to delete: {:?}", e);
            DriverError::DatabaseError
        })
    }

    #[tracing::instrument(
        name = "db.drivers.collect_and_delete_driver_documents",
        skip(self),
        fields(db.system = "postgresql", db.operation = "DELETE", driver_id = %driver_id)
    )]
    async fn collect_and_delete_driver_documents(
        &self,
        driver_id: Uuid,
    ) -> Result<Vec<String>, DriverError> {
        let rows = sqlx::query_as::<_, (String,)>(
            r#"
            DELETE FROM documents
            WHERE pk_document_id IN (
                SELECT wd.fk_document_id
                FROM workday_documents wd
                WHERE wd.fk_driver_id = $1
                AND wd.fk_document_id IS NOT NULL

                UNION

                SELECT wd.fk_archive_document_id
                FROM workday_documents wd
                WHERE wd.fk_driver_id = $1
                AND wd.fk_archive_document_id IS NOT NULL

                UNION

                SELECT dma.fk_document_id
                FROM driver_mail_attachments dma
                JOIN driver_mails dm ON dm.pk_driver_mail_id = dma.fk_driver_mail_id
                WHERE dm.fk_driver_id = $1
            )
            RETURNING s3_file_path
            "#,
        )
        .bind(driver_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            error!(
                "Failed to collect and delete documents for driver {}: {:?}",
                driver_id, e
            );
            DriverError::DatabaseError
        })?;

        Ok(rows.into_iter().map(|(path,)| path).collect())
    }
}
