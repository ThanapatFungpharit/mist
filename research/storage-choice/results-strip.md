| benchmark | N | configuration | layout | lines | executed | note |
|---|---:|---|---|---:|---:|---|
| sequential | 200 | default (bank1..5) | memory | 227 | 4033 |  |
| sequential | 200 | default (no memory) | keyed | 264 | 5666 |  |
| sequential | 200 | memory | memory | 227 | 4033 |  |
| sequential | 200 | memory, fills as loops | memory | 31 | 4434 | init as loops;  |
| sequential | 200 | keyed | keyed | 264 | 5666 |  |
| sequential | 200 | spanned (cells) | spanned x4 | 247 | 4977 |  |
| sequential | 500 | default (bank1..5) | memory | 527 | 10033 |  |
| sequential | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sequential | 500 | memory | memory | 527 | 10033 |  |
| sequential | 500 | memory, fills as loops | memory | 31 | 11034 | init as loops;  |
| sequential | 500 | spanned (cells) | spanned x8 | 551 | 12325 |  |
| sequential | 2000 | default (bank1..5) | spanned x4 | 63 | 52181 | init as loops;  |
| sequential | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sequential | 2000 | spanned (banks) | spanned x4 | 63 | 52181 | init as loops;  |
| random | 200 | default (bank1..5) | memory | 230 | 18313 |  |
| random | 200 | default (no memory) | keyed | 267 | 22946 |  |
| random | 200 | memory | memory | 230 | 18313 |  |
| random | 200 | memory, fills as loops | memory | 34 | 18714 | init as loops;  |
| random | 200 | keyed | keyed | 267 | 22946 |  |
| random | 200 | spanned (cells) | spanned x4 | 240 | 25217 |  |
| random | 500 | default (bank1..5) | memory | 530 | 18613 |  |
| random | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| random | 500 | memory | memory | 530 | 18613 |  |
| random | 500 | memory, fills as loops | memory | 34 | 19614 | init as loops;  |
| random | 500 | spanned (cells) | spanned x8 | 544 | 25521 |  |
| random | 2000 | default (bank1..5) | spanned x4 | 56 | 31021 | init as loops;  |
| random | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| random | 2000 | spanned (banks) | spanned x4 | 56 | 31021 | init as loops;  |
| sparse-init | 200 | default (bank1..5) | memory | 222 | 1769 |  |
| sparse-init | 200 | default (no memory) | keyed | 262 | 2425 |  |
| sparse-init | 200 | memory | memory | 222 | 1769 |  |
| sparse-init | 200 | memory, fills as loops | memory | 26 | 2170 | init as loops;  |
| sparse-init | 200 | keyed | keyed | 262 | 2425 |  |
| sparse-init | 200 | spanned (cells) | spanned x4 | 235 | 2706 |  |
| sparse-init | 500 | default (bank1..5) | memory | 522 | 2069 |  |
| sparse-init | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sparse-init | 500 | memory | memory | 522 | 2069 |  |
| sparse-init | 500 | memory, fills as loops | memory | 26 | 3070 | init as loops;  |
| sparse-init | 500 | spanned (cells) | spanned x8 | 539 | 3010 |  |
| sparse-init | 2000 | default (bank1..5) | spanned x4 | 51 | 8510 | init as loops;  |
| sparse-init | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sparse-init | 2000 | spanned (banks) | spanned x4 | 51 | 8510 | init as loops;  |
| read-heavy | 200 | default (bank1..5) | memory | 21 | 26009 |  |
| read-heavy | 200 | default (no memory) | keyed | 61 | 36445 |  |
| read-heavy | 200 | memory | memory | 21 | 26009 |  |
| read-heavy | 200 | memory, fills as loops | memory | 21 | 26009 | init as loops;  |
| read-heavy | 200 | keyed | keyed | 61 | 36445 |  |
| read-heavy | 200 | spanned (cells) | spanned x4 | 37 | 41251 |  |
| read-heavy | 500 | default (bank1..5) | memory | 21 | 27509 |  |
| read-heavy | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| read-heavy | 500 | memory | memory | 21 | 27509 |  |
| read-heavy | 500 | memory, fills as loops | memory | 21 | 27509 | init as loops;  |
| read-heavy | 500 | spanned (cells) | spanned x8 | 41 | 43091 |  |
| read-heavy | 2000 | default (bank1..5) | spanned x4 | 37 | 52051 |  |
| read-heavy | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| read-heavy | 2000 | spanned (banks) | spanned x4 | 37 | 52051 |  |
| const-index | 200 | default (bank1..5) | scalar | 24 | 11013 |  |
| const-index | 200 | default (no memory) | scalar | 24 | 11013 |  |
| const-index | 200 | memory | memory | 27 | 11016 |  |
| const-index | 200 | memory, fills as loops | memory | 27 | 11016 | init as loops;  |
| const-index | 200 | keyed | keyed | 60 | 11049 |  |
| const-index | 200 | spanned (cells) | spanned x4 | 31 | 11020 |  |
| const-index | 500 | default (bank1..5) | scalar | 24 | 11013 |  |
| const-index | 500 | default (no memory) | scalar | 24 | 11013 |  |
| const-index | 500 | memory | memory | 27 | 11016 |  |
| const-index | 500 | memory, fills as loops | memory | 27 | 11016 | init as loops;  |
| const-index | 500 | spanned (cells) | spanned x8 | 35 | 11024 |  |
| const-index | 2000 | default (bank1..5) | scalar | 24 | 11013 |  |
| const-index | 2000 | default (no memory) | scalar | 24 | 11013 |  |
| const-index | 2000 | spanned (banks) | spanned x4 | 31 | 11020 |  |
| bool-flags | 200 | default (bank1..5) | memory | 226 | 17036 |  |
| bool-flags | 200 | default (no memory) | keyed | 266 | 21026 |  |
| bool-flags | 200 | memory | memory | 226 | 17036 |  |
| bool-flags | 200 | memory, fills as loops | memory | 30 | 17437 | init as loops;  |
| bool-flags | 200 | keyed | keyed | 266 | 21026 |  |
| bool-flags | 200 | spanned (cells) | spanned x4 | 244 | 22609 |  |
| bool-flags | 200 | packed, words keyed | packed | 56 | 38806 |  |
| bool-flags | 200 | packed, words in bank1 | packed | 49 | 35241 |  |
| bool-flags | 500 | default (bank1..5) | memory | 526 | 18556 |  |
| bool-flags | 500 | default (no memory) | packed | 63 | 40993 |  |
| bool-flags | 500 | memory | memory | 526 | 18556 |  |
| bool-flags | 500 | memory, fills as loops | memory | 30 | 19557 | init as loops;  |
| bool-flags | 500 | spanned (cells) | spanned x8 | 548 | 24469 |  |
| bool-flags | 500 | packed, words keyed | packed | 63 | 40993 |  |
| bool-flags | 500 | packed, words in bank1 | packed | 55 | 37415 |  |
| bool-flags | 2000 | default (bank1..5) | spanned x4 | 60 | 37673 | init as loops;  |
| bool-flags | 2000 | default (no memory) | packed | 96 | 52046 |  |
| bool-flags | 2000 | spanned (banks) | spanned x4 | 60 | 37673 | init as loops;  |
| bool-flags | 2000 | packed, words keyed | packed | 96 | 52046 |  |
| bool-flags | 2000 | packed, words in bank1 | packed | 83 | 48407 |  |
| sieve | 200 | default (bank1..5) | memory | 231 | 1950 |  |
| sieve | 200 | default (no memory) | keyed | 273 | 2718 |  |
| sieve | 200 | memory | memory | 231 | 1950 |  |
| sieve | 200 | memory, fills as loops | memory | 35 | 2351 | init as loops;  |
| sieve | 200 | keyed | keyed | 273 | 2718 |  |
| sieve | 200 | spanned (cells) | spanned x4 | 252 | 2692 |  |
| sieve | 200 | packed, words keyed | packed | 62 | 3553 |  |
| sieve | 200 | packed, words in bank1 | packed | 53 | 3208 |  |
| sieve | 500 | default (bank1..5) | memory | 531 | 5083 |  |
| sieve | 500 | default (no memory) | packed | 69 | 9482 |  |
| sieve | 500 | memory | memory | 531 | 5083 |  |
| sieve | 500 | memory, fills as loops | memory | 35 | 6084 | init as loops;  |
| sieve | 500 | spanned (cells) | spanned x8 | 556 | 7080 |  |
| sieve | 500 | packed, words keyed | packed | 69 | 9482 |  |
| sieve | 500 | packed, words in bank1 | packed | 59 | 8514 |  |
| sieve | 2000 | default (bank1..5) | spanned x4 | 68 | 34464 | init as loops;  |
| sieve | 2000 | default (no memory) | packed | 102 | 41695 |  |
| sieve | 2000 | spanned (banks) | spanned x4 | 68 | 34464 | init as loops;  |
| sieve | 2000 | packed, words keyed | packed | 102 | 41695 |  |
| sieve | 2000 | packed, words in bank1 | packed | 87 | 37168 |  |
| strings | 200 | default (bank1..5) | memory | 228 | 5678 |  |
| strings | 200 | default (no memory) | keyed | 267 | 7311 |  |
| strings | 200 | memory | memory | 228 | 5678 |  |
| strings | 200 | memory, fills as loops | memory | 32 | 6079 | init as loops;  |
| strings | 200 | keyed | keyed | 267 | 7311 |  |
| strings | 200 | spanned (cells) | spanned x4 | 246 | 7717 |  |
| strings | 500 | default (bank1..5) | memory | 528 | 7278 |  |
| strings | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| strings | 500 | memory | memory | 528 | 7278 |  |
| strings | 500 | memory, fills as loops | memory | 32 | 8279 | init as loops;  |
| strings | 500 | spanned (cells) | spanned x8 | 550 | 9657 |  |
| strings | 2000 | default (bank1..5) | spanned x4 | 62 | 22655 | init as loops;  |
| strings | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| strings | 2000 | spanned (banks) | spanned x4 | 62 | 22655 | init as loops;  |
| enum | 200 | default (bank1..5) | memory | 225 | 5609 |  |
| enum | 200 | default (no memory) | keyed | 267 | 7245 |  |
| enum | 200 | memory | memory | 225 | 5609 |  |
| enum | 200 | memory, fills as loops | memory | 29 | 6010 | init as loops;  |
| enum | 200 | keyed | keyed | 267 | 7245 |  |
| enum | 200 | spanned (cells) | spanned x4 | 246 | 7651 |  |
| enum | 500 | default (bank1..5) | memory | 525 | 7259 |  |
| enum | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| enum | 500 | memory | memory | 525 | 7259 |  |
| enum | 500 | memory, fills as loops | memory | 29 | 8260 | init as loops;  |
| enum | 500 | spanned (cells) | spanned x8 | 550 | 9641 |  |
| enum | 2000 | default (bank1..5) | spanned x4 | 62 | 22655 | init as loops;  |
| enum | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| enum | 2000 | spanned (banks) | spanned x4 | 62 | 22655 | init as loops;  |
