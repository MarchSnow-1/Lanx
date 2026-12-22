//! Lanx Server 的配置加载、鉴权、上报摄入与监听入口
//! Configuration loading, authentication, report ingestion and listener entry points for Lanx Server

#![forbid(unsafe_code)]

pub mod app;
pub mod auth;
pub mod budget;
pub mod config;
pub mod day;
pub mod ddns;
pub mod files;
pub mod ingest;
pub mod listeners;
pub mod mfa;
pub mod notifications;
pub mod random;
pub mod rate_limit;
pub mod scheduler;
pub mod services;
pub mod session;
pub mod static_files;
pub mod web;
