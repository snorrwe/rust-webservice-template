_default:
    @just --list

watch:
    cargo watch -x r

add-migration name:
    sqlx migrate add {{ name }} -r
