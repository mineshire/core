use super::permissions::Permission::{Backups, Read};
use super::tool::{forward, req, Tool, ID};

const FILE: super::tool::Arg = req("file", "string", "The backup’s file name, as listed by list_backups.");

pub const TOOLS: &[Tool] = &[
    forward("list_backups", "backup_list", Read, "Lists the backups of every server with their file, size and date.", &[]),
    forward("create_backup", "backup_create", Backups, "Makes a backup of a server now. Safe while the server runs.", &[ID]),
    forward("restore_backup", "backup_restore", Backups, "Puts a backup back over the server’s files. Changes made since that backup are lost.", &[ID, FILE]),
    forward("delete_backup", "backup_delete", Backups, "Deletes one backup file. This can’t be undone.", &[ID, FILE]),
];
