#!/bin/sh
# Output that is hard for a terminal to draw, for examples/screenshot.rs.
printf '\033[1mbold\033[0m \033[3mitalic\033[0m \033[4munderline\033[0m \033[4:3;58;5;203mcurly\033[0m \033[9mstrike\033[0m \033[7minverse\033[0m \033[2mdim\033[0m\n'
for color in 0 1 2 3 4 5 6 7; do printf '\033[4%sm   \033[10%sm   ' "$color" "$color"; done
printf '\033[0m\n'
column=0
while [ $column -lt 60 ]; do
    printf '\033[48;2;%d;%d;%dm ' $((column * 4)) $((90 + column)) $((255 - column * 4))
    column=$((column + 1))
done
printf '\033[0m\n'
printf 'Türkçe: ğüşiöç ĞÜŞİÖÇ ıI   Ελληνικά   кириллица\n'
printf 'wide: 漢字かな|  emoji: 😀🚀👍|  symbols: ✻ ⏺ ⎿ ❯ ✓ ✗ ● ◐|\n'
printf '╭──────────────┬──────╮  ▐▛███▜▌   ▁▂▃▄▅▆▇█\n'
printf '│ box drawing  │ 1234 │ ▝▜█████▛▘  ░▒▓█\n'
printf '╰──────────────┴──────╯   ▘▘ ▝▝    ▏▎▍▌▋▊▉█\n'
printf 'link: https://github.com/SalahiAltinci/terminaltor\n'
