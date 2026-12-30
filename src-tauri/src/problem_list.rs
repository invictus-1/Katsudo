//! What can go wrong in Katsudō: a number that never changes, where it was, what happened, what to try.
//! These words are all the problem log ever says (see `problems.rs`).
//!
//! Katsudō knows what you do all day, so some things are left out or said without detail on purpose:
//! a name or key a website didn't accept, a cancelled import, Windows' question answered with no.
//! A game's session that couldn't be saved is only "something counted", and a break or goal note that
//! couldn't be shown only "a window".

pub const APP: &str = "Katsudō";

/// The app's own source files, the only names an entry may give as its place. A test compares them
/// with the folders in `SOURCES`.
pub const FILES: &[&str] = &[
    "account.rs", "backup.rs", "breaks.rs", "compare.rs", "counter.rs", "counts.rs", "db.rs", "elevation.rs", "flow.rs", "goals.rs",
    "hooks.rs", "katsudo.rs", "keys.rs", "main.rs", "mod.rs", "overlay.rs", "pads.rs", "private.rs", "problem_list.rs", "problems.rs", "problems_test.rs",
    "queries.rs", "rhythm.rs", "search.rs", "session.rs", "tags.rs", "timeline.rs", "tracker.rs", "trouble.rs", "updates.rs", "uptime.rs",
    "win.rs", "words.rs", "wrapped.rs",
];
#[cfg(test)]
pub const SOURCES: &[&str] = &["src"];

crate::problems! {
    Crash = 1, "Inside Katsudō", "Something failed that shouldn't have.", "If it keeps happening, copy the report below and send it to whoever helps you with Katsudō.";
    ClosedUnexpectedly = 2, "The last time Katsudō was open", "It ended without closing. It crashed, or it was ended from outside, in Task Manager for example.", "If it keeps happening, look for other entries around the same time.";
    Page = 3, "Katsudō's window", "Part of the window stopped working.", "Close the window, wait a minute, then open it again from the tray.";

    Open = 10, "Starting", "The database couldn't be opened, so Katsudō couldn't start.", "Restart your PC. If it stays, there are snapshots in the backups folder beside the database.";
    Save = 11, "Saving", "Something that was counted, or a setting, couldn't be written to the database.", "Check that the disk isn't full. Katsudō tries again by itself with what was counted.";
    Lists = 12, "Search, tags and flow", "They couldn't be brought up to date, so they may miss the newest hours.", "Nothing to do. Katsudō tries again by itself.";
    Read = 13, "Katsudō's window", "A page couldn't get what it should show.", "Open the page again.";

    Busy = 15, "The database", "Another program, or another part of Katsudō, was using it.", "Close other programs that have the database open, such as a database viewer.";
    Full = 16, "The database", "The disk is full.", "Make room on the disk Katsudō's database is on.";
    Damaged = 17, "The database", "The file is damaged.", "Restore a snapshot on the Backups page. If Katsudō doesn't open, it offers its newest good one. The damaged file is kept. If that fails, delete nothing and ask for help.";
    Denied = 18, "The database", "Windows couldn't read or write the file.", "Restart your PC. If it stays, an antivirus or a failing disk may be the reason.";

    Backup = 20, "Backups", "A snapshot couldn't be made.", "Check that the disk isn't full, then press \"Back up now\" on the Backups page.";
    BackupCheck = 21, "Backups", "A snapshot was made, but it failed its check.", "Press \"Back up now\" on the Backups page. If that fails too, the disk may be failing.";
    BackupList = 22, "Backups", "The list of snapshots couldn't be read or repaired.", "Look on the Backups page whether your snapshots are there.";
    Restore = 23, "Backups", "A snapshot couldn't be restored.", "Try it again, or pick another snapshot.";

    Import = 30, "Importing", "An import, or bringing in another PC's history, stopped with an error.", "Try it again. What was there before is still there.";
    ImportWeb = 31, "Importing", "A website the history comes from had a problem, or couldn't be reached.", "Check the internet connection and try again later.";
    ImportDates = 32, "Importing", "Some entries had a date Katsudō can't read, so they were left out.", "Look for a newer Katsudō, then import again.";
    Sync = 33, "The sync folder", "It couldn't be read or written.", "Check that the folder is still there and that its drive is connected.";

    Export = 34, "Other PCs", "This PC's history couldn't be exported.", "Check the destination and available space, then export again.";
    RemovePc = 35, "Other PCs", "Another PC's history couldn't be removed.", "Wait for any import or restore to finish and try again.";

    Hook = 40, "Counting keys and clicks", "Windows didn't let Katsudō listen for them, so they weren't counted.", "Quit Katsudō from the tray and open it again. An antivirus may have stopped it.";
    Counter = 41, "Counting in apps run as administrator", "The counter couldn't be added or removed.", "Try the switch again. An antivirus may have stopped it.";
    Overlay = 42, "The overlay for streams", "Its address on this PC is in use by another program.", "Close the other program, or restart your PC.";
    Window = 43, "Katsudō's windows", "A window couldn't be opened.", "Try it again from the tray. If it stays, restart your PC.";
    Autostart = 44, "Starting with Windows", "The switch couldn't be changed.", "Look at Startup apps in Windows' settings. An antivirus may have stopped it.";
    SignOut = 45, "Watching for Windows shutting down", "Katsudō couldn't listen for it, so the last minutes before a shutdown may be missing.", "Quit Katsudō before you shut down, or restart it.";

    UpdateCheck = 50, "Looking for a newer Katsudō", "GitHub couldn't be reached, or had a problem.", "Check the internet connection. Katsudō looks again by itself if that is turned on.";
    UpdateInstall = 51, "Installing an update", "It couldn't be downloaded or started.", "Try it again, or get it from Katsudō's page on GitHub.";
    UpdateRefused = 52, "Installing an update", "The download isn't signed by Katsudō as the version it should be, so it wasn't installed.", "Try it again later. If it stays, get it from Katsudō's page on GitHub.";
}
