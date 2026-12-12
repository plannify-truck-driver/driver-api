use clap::{Parser, Subcommand};
use dotenv::dotenv;
use plannify_driver_api_core::{ServiceConfig, application::create_repositories};
use tracing_subscriber::EnvFilter;

mod config;
mod jobs;

use config::Config;

#[derive(Parser)]
#[command(name = "job", about = "Plannify Driver job runner")]
struct Cli {
    #[command(subcommand)]
    command: JobCommand,

    #[command(flatten)]
    config: Config,
}

#[derive(Subcommand)]
enum JobCommand {
    /// Delete expired workday garbage entries
    DeleteGarbage,

    /// Generate workday documents for months older than N months that have no document yet
    GenerateDocuments {
        #[arg(
            long,
            env = "DOCUMENT_GENERATION_MONTHS_AGO",
            help = "Number of months in the past to use as cutoff"
        )]
        months_ago: u32,
    },

    /// Send monthly workday reports by email to drivers who have enabled the preference
    SendMonthlyReports,

    /// Permanently delete accounts whose deactivation date has passed (DB + S3)
    PurgeDeactivatedAccounts,

    /// Delete DB document records with no S3 file, and S3 objects with no DB record
    ReconcileDocuments,

    /// Archive to CSV (S3), then delete, the workdays of months older than N months whose PDF is generated
    ArchiveWorkdays {
        #[arg(
            long,
            env = "WORKDAY_ARCHIVE_MONTHS_AGO",
            help = "Number of months in the past to use as cutoff"
        )]
        months_ago: u32,
    },
}

#[tokio::main]
async fn main() {
    dotenv().ok();

    let cli = Cli::parse();
    let config = &cli.config;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let repos = match create_repositories(
        &config.database_url,
        &config.redis_url,
        config.smtp.to_client(),
        config.smtp.to_transport(),
        config.frontend_url.clone(),
        false,
        "Europe/Brussels",
        &config.pdf_service_endpoint,
        &config.s3.access_key,
        &config.s3.secret_key,
        &config.s3.endpoint,
        &config.s3.region,
        &config.s3.bucket_name,
        ServiceConfig {
            workday_garbage_retention_days: config.workday_garbage_retention_days,
            account_deactivation_days: config.account_deactivation_days,
            workday_creation_limit: 50,
            max_login_attempts: 10,
            ..ServiceConfig::default()
        },
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("Failed to initialize repositories: {}", e);
            std::process::exit(1);
        }
    };

    let exit_code = match cli.command {
        JobCommand::DeleteGarbage => jobs::delete_garbage::run(&repos).await,
        JobCommand::GenerateDocuments { months_ago } => {
            jobs::generate_documents::run(&repos, months_ago).await
        }
        JobCommand::SendMonthlyReports => jobs::send_monthly_reports::run(&repos).await,
        JobCommand::PurgeDeactivatedAccounts => jobs::purge_deactivated_accounts::run(&repos).await,
        JobCommand::ReconcileDocuments => jobs::reconcile_documents::run(&repos).await,
        JobCommand::ArchiveWorkdays { months_ago } => {
            jobs::archive_workdays::run(&repos, months_ago).await
        }
    };

    if exit_code == 0 {
        tracing::info!("Job completed successfully");

        if let Err(e) = reqwest::get(&config.uptime_url).await {
            tracing::warn!("Failed to ping uptime URL: {}", e);
        } else {
            tracing::info!("Pinged uptime URL successfully");
        }
    } else {
        tracing::error!("Job failed with exit code {}", exit_code);
    }

    repos.shutdown_pool().await;

    std::process::exit(exit_code);
}
