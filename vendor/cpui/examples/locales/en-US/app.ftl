## Window
title = Notes

## Files
files-selected = { $count ->
    [0] No files
    [one] One file
   *[other] { $count } files
}
add-file = Add a file
    .tooltip = Adds an empty file

## Deleting
delete = Delete
delete-title = Delete all files?
delete-body = { $count ->
    [one] The file is removed. This cannot be undone.
   *[other] The { $count } files are removed. This cannot be undone.
}
deleted = Deleted { $count } files
