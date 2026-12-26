//! Unified Document-to-Markdown engine for XwX Deck (`xwx-doc` / `xwx-feishu`):
//! combines Feishu DocX/Wiki/Sheet/Bitable/Board export and Excel/CSV workbook conversion.
extern crate self as xwx_feishu;
pub mod api;
pub mod auth;
pub mod bitable;
pub mod board;
pub mod cli;
pub mod compact;
pub mod docx;
pub mod excel;
pub mod excel_vision;
pub mod parsing;
pub mod pipeline;
pub mod sheet;
pub mod vlm;
pub mod xlsx;
