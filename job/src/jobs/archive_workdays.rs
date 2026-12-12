use chrono::Utc;
use futures::{StreamExt, stream};
use plannify_driver_api_core::{
    application::DriverRepositories,
    domain::{
        storage::port::StorageRepository,
        workday::{
            entities::{
                document_generation_cutoff, workday_archive_file_name, workday_archive_s3_key,
                workdays_to_csv,
            },
            port::{WorkdayCacheRepository, WorkdayDatabaseRepository},
        },
    },
};
use tracing::{error, info};
use uuid::Uuid;

pub async fn run(repos: &DriverRepositories, months_ago: u32) -> i32 {
    run_inner(
        &repos.workday_database_repository,
        &repos.workday_cache_repository,
        &repos.storage_repository,
        months_ago,
    )
    .await
}

/// Months archived in parallel.
const CONCURRENCY: usize = 4;

async fn run_inner<WDB, WC, SR>(workday_db: &WDB, cache: &WC, storage: &SR, months_ago: u32) -> i32
where
    WDB: WorkdayDatabaseRepository,
    WC: WorkdayCacheRepository,
    SR: StorageRepository,
{
    info!("Starting archive_workdays job");

    let before = document_generation_cutoff(Utc::now().date_naive(), months_ago);

    let months = match workday_db.get_archivable_months(before).await {
        Ok(m) => m,
        Err(e) => {
            error!("Failed to fetch archivable months: {}", e);
            return 1;
        }
    };

    let total = months.len();
    if total == 0 {
        info!("No workday month to archive");
        return 0;
    }

    info!("Found {} month(s) to archive before {}", total, before);

    let results: Vec<bool> = stream::iter(&months)
        .map(|(driver_id, month, year)| {
            archive_one(workday_db, cache, storage, *driver_id, *month, *year)
        })
        .buffer_unordered(CONCURRENCY)
        .collect()
        .await;

    let failed = results.iter().filter(|ok| !**ok).count();
    info!(
        total,
        archived = total - failed,
        failed,
        "archive_workdays job completed"
    );

    if failed > 0 { 1 } else { 0 }
}

async fn archive_one<WDB, WC, SR>(
    workday_db: &WDB,
    cache: &WC,
    storage: &SR,
    driver_id: Uuid,
    month: i32,
    year: i32,
) -> bool
where
    WDB: WorkdayDatabaseRepository,
    WC: WorkdayCacheRepository,
    SR: StorageRepository,
{
    // Workdays in the garbage are excluded: the driver already deleted them.
    let workdays = match workday_db
        .get_workdays_by_month(driver_id, month, year)
        .await
    {
        Ok(rows) => rows.iter().map(|w| w.to_workday()).collect::<Vec<_>>(),
        Err(e) => {
            error!(driver_id = %driver_id, month, year, error = ?e, "Failed to read workdays");
            return false;
        }
    };

    let s3_key = workday_archive_s3_key(driver_id, month, year);

    // Upload first: if the DB step then fails, nothing is deleted and
    // reconcile_documents removes the orphan S3 object.
    if let Err(e) = storage
        .upload(&s3_key, workdays_to_csv(&workdays).into(), "text/csv")
        .await
    {
        error!(driver_id = %driver_id, month, year, error = ?e, "Failed to upload archive to S3");
        return false;
    }

    let deleted = match workday_db
        .archive_workday_month(
            driver_id,
            month,
            year,
            s3_key,
            workday_archive_file_name(month, year),
        )
        .await
    {
        Ok(n) => n,
        Err(e) => {
            error!(driver_id = %driver_id, month, year, error = ?e, "Failed to archive workday month");
            return false;
        }
    };

    let _ = cache.delete_workdays_by_month(driver_id, month, year).await;
    let _ = cache.delete_key(driver_id, "workdays:period").await;

    info!(driver_id = %driver_id, month, year, deleted, "Workday month archived");
    true
}

#[cfg(test)]
mod tests {
    use super::run_inner;
    use chrono::{Datelike, Months, NaiveDate, NaiveTime, Utc};
    use plannify_driver_api_core::domain::{
        storage::port::{MockStorageRepository, StorageRepository},
        workday::{
            entities::{CreateWorkdayRequest, workday_archive_s3_key},
            port::{
                MockWorkdayCacheRepository, MockWorkdayDatabaseRepository,
                WorkdayDatabaseRepository,
            },
        },
    };
    use uuid::Uuid;

    fn t(h: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, 0, 0).unwrap()
    }

    async fn add_workday(db: &MockWorkdayDatabaseRepository, driver_id: Uuid, date: NaiveDate) {
        db.create_workday(
            driver_id,
            CreateWorkdayRequest {
                date,
                start_time: t(6),
                end_time: Some(t(16)),
                rest_time: t(1),
                overnight_rest: false,
            },
        )
        .await
        .unwrap();
    }

    fn months_back(n: u32) -> NaiveDate {
        let d = Utc::now().date_naive() - Months::new(n);
        NaiveDate::from_ymd_opt(d.year(), d.month(), 10).unwrap()
    }

    #[tokio::test]
    async fn test_archives_month_with_document_and_keeps_the_rest() {
        let db = MockWorkdayDatabaseRepository::new();
        let storage = MockStorageRepository::new();
        let driver = Uuid::new_v4();

        let old = months_back(6); // PDF generated, old enough → archived
        let no_pdf = months_back(5); // no PDF → kept
        let recent = months_back(1); // PDF generated but too recent → kept
        for d in [old, no_pdf, recent] {
            add_workday(&db, driver, d).await;
        }
        for d in [old, recent] {
            db.create_workday_document(
                driver,
                d.month() as i32,
                d.year(),
                "pdf".into(),
                "pdf".into(),
            )
            .await
            .unwrap();
        }

        let code = run_inner(&db, &MockWorkdayCacheRepository::new(), &storage, 3).await;
        assert_eq!(code, 0);

        let month_of = |d: NaiveDate| (d.month() as i32, d.year());
        let (m, y) = month_of(old);
        assert!(
            db.get_workdays_by_month(driver, m, y)
                .await
                .unwrap()
                .is_empty()
        );
        let path = db.get_workday_archive_s3_path(driver, m, y).await.unwrap();
        assert_eq!(path, Some(workday_archive_s3_key(driver, m, y)));
        let csv = storage.download(&path.unwrap()).await.unwrap();
        assert!(
            String::from_utf8(csv.to_vec())
                .unwrap()
                .contains(&format!("{},06:00,16:00,01:00,false", old))
        );

        for d in [no_pdf, recent] {
            let (m, y) = month_of(d);
            assert_eq!(
                db.get_workdays_by_month(driver, m, y).await.unwrap().len(),
                1
            );
            assert!(
                db.get_workday_archive_s3_path(driver, m, y)
                    .await
                    .unwrap()
                    .is_none()
            );
        }

        // Second run: nothing left to archive
        assert_eq!(
            run_inner(&db, &MockWorkdayCacheRepository::new(), &storage, 3).await,
            0
        );
    }

    #[tokio::test]
    async fn test_nothing_to_archive_returns_success() {
        let code = run_inner(
            &MockWorkdayDatabaseRepository::new(),
            &MockWorkdayCacheRepository::new(),
            &MockStorageRepository::new(),
            3,
        )
        .await;
        assert_eq!(code, 0);
    }
}
