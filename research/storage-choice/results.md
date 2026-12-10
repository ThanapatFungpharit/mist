| benchmark | N | configuration | layout | lines | executed | note |
|---|---:|---|---|---:|---:|---|
| sequential | 200 | default (bank1..5) | memory | 227 | 4033 |  |
| sequential | 200 | default (no memory) | keyed | 264 | 5666 |  |
| sequential | 200 | memory | memory | 227 | 4033 |  |
| sequential | 200 | memory, fills as loops | memory | 31 | 4434 | init as loops;  |
| sequential | 200 | keyed | keyed | 264 | 5666 |  |
| sequential | 200 | spanned (cells) | spanned x4 | 239 | 7237 |  |
| sequential | 500 | default (bank1..5) | memory | 527 | 10033 |  |
| sequential | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sequential | 500 | memory | memory | 527 | 10033 |  |
| sequential | 500 | memory, fills as loops | memory | 31 | 11034 | init as loops;  |
| sequential | 500 | spanned (cells) | spanned x8 | 543 | 18041 |  |
| sequential | 2000 | default (bank1..5) | spanned x4 | 55 | 76041 | init as loops;  |
| sequential | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sequential | 2000 | spanned (banks) | spanned x4 | 55 | 76041 | init as loops;  |
| random | 200 | default (bank1..5) | memory | 230 | 18313 |  |
| random | 200 | default (no memory) | keyed | 267 | 22946 |  |
| random | 200 | memory | memory | 230 | 18313 |  |
| random | 200 | memory, fills as loops | memory | 34 | 18714 | init as loops;  |
| random | 200 | keyed | keyed | 267 | 22946 |  |
| random | 200 | spanned (cells) | spanned x4 | 242 | 27517 |  |
| random | 500 | default (bank1..5) | memory | 530 | 18613 |  |
| random | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| random | 500 | memory | memory | 530 | 18613 |  |
| random | 500 | memory, fills as loops | memory | 34 | 19614 | init as loops;  |
| random | 500 | spanned (cells) | spanned x8 | 546 | 27821 |  |
| random | 2000 | default (bank1..5) | spanned x4 | 58 | 33321 | init as loops;  |
| random | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| random | 2000 | spanned (banks) | spanned x4 | 58 | 33321 | init as loops;  |
| sparse-init | 200 | default (bank1..5) | memory | 222 | 1769 |  |
| sparse-init | 200 | default (no memory) | keyed | 262 | 2425 |  |
| sparse-init | 200 | memory | memory | 222 | 1769 |  |
| sparse-init | 200 | memory, fills as loops | memory | 26 | 2170 | init as loops;  |
| sparse-init | 200 | keyed | keyed | 262 | 2425 |  |
| sparse-init | 200 | spanned (cells) | spanned x4 | 237 | 3016 |  |
| sparse-init | 500 | default (bank1..5) | memory | 522 | 2069 |  |
| sparse-init | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sparse-init | 500 | memory | memory | 522 | 2069 |  |
| sparse-init | 500 | memory, fills as loops | memory | 26 | 3070 | init as loops;  |
| sparse-init | 500 | spanned (cells) | spanned x8 | 541 | 3320 |  |
| sparse-init | 2000 | default (bank1..5) | spanned x4 | 53 | 8820 | init as loops;  |
| sparse-init | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sparse-init | 2000 | spanned (banks) | spanned x4 | 53 | 8820 | init as loops;  |
| read-heavy | 200 | default (bank1..5) | memory | 221 | 26209 |  |
| read-heavy | 200 | default (no memory) | keyed | 261 | 36645 |  |
| read-heavy | 200 | memory | memory | 221 | 26209 |  |
| read-heavy | 200 | memory, fills as loops | memory | 25 | 26610 | init as loops;  |
| read-heavy | 200 | keyed | keyed | 261 | 36645 |  |
| read-heavy | 200 | spanned (cells) | spanned x4 | 236 | 47016 |  |
| read-heavy | 500 | default (bank1..5) | memory | 521 | 28009 |  |
| read-heavy | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| read-heavy | 500 | memory | memory | 521 | 28009 |  |
| read-heavy | 500 | memory, fills as loops | memory | 25 | 29010 | init as loops;  |
| read-heavy | 500 | spanned (cells) | spanned x8 | 540 | 50020 |  |
| read-heavy | 2000 | default (bank1..5) | spanned x4 | 52 | 69020 | init as loops;  |
| read-heavy | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| read-heavy | 2000 | spanned (banks) | spanned x4 | 52 | 69020 | init as loops;  |
| const-index | 200 | default (bank1..5) | scalar | 221 | 11210 |  |
| const-index | 200 | default (no memory) | scalar | 221 | 11210 |  |
| const-index | 200 | memory | memory | 224 | 11213 |  |
| const-index | 200 | memory, fills as loops | memory | 28 | 11614 | init as loops;  |
| const-index | 200 | keyed | keyed | 257 | 11246 |  |
| const-index | 200 | spanned (cells) | spanned x4 | 228 | 11217 |  |
| const-index | 500 | default (bank1..5) | scalar | 521 | 11510 |  |
| const-index | 500 | default (no memory) | scalar | 521 | 11510 |  |
| const-index | 500 | memory | memory | 524 | 11513 |  |
| const-index | 500 | memory, fills as loops | memory | 28 | 12514 | init as loops;  |
| const-index | 500 | spanned (cells) | spanned x8 | 532 | 11521 |  |
| const-index | 2000 | default (bank1..5) | — | — | — | the program needs 2020 instructions, more than the 1000 a processor ho |
| const-index | 2000 | default (no memory) | — | — | — | the program needs 2020 instructions, more than the 1000 a processor ho |
| const-index | 2000 | spanned (banks) | spanned x4 | 44 | 17021 | init as loops;  |
| bool-flags | 200 | default (bank1..5) | memory | 226 | 17036 |  |
| bool-flags | 200 | default (no memory) | keyed | 266 | 21026 |  |
| bool-flags | 200 | memory | memory | 226 | 17036 |  |
| bool-flags | 200 | memory, fills as loops | memory | 30 | 17437 | init as loops;  |
| bool-flags | 200 | keyed | keyed | 266 | 21026 |  |
| bool-flags | 200 | spanned (cells) | spanned x4 | 241 | 24951 |  |
| bool-flags | 200 | packed, words keyed | packed | 52 | 41144 |  |
| bool-flags | 200 | packed, words in bank1 | packed | 45 | 37187 |  |
| bool-flags | 500 | default (bank1..5) | memory | 526 | 18556 |  |
| bool-flags | 500 | default (no memory) | packed | 59 | 44171 |  |
| bool-flags | 500 | memory | memory | 526 | 18556 |  |
| bool-flags | 500 | memory, fills as loops | memory | 30 | 19557 | init as loops;  |
| bool-flags | 500 | spanned (cells) | spanned x8 | 545 | 27675 |  |
| bool-flags | 500 | packed, words keyed | packed | 59 | 44171 |  |
| bool-flags | 500 | packed, words in bank1 | packed | 51 | 39613 |  |
| bool-flags | 2000 | default (bank1..5) | spanned x4 | 57 | 45415 | init as loops;  |
| bool-flags | 2000 | default (no memory) | packed | 92 | 59444 |  |
| bool-flags | 2000 | spanned (banks) | spanned x4 | 57 | 45415 | init as loops;  |
| bool-flags | 2000 | packed, words keyed | packed | 92 | 59444 |  |
| bool-flags | 2000 | packed, words in bank1 | packed | 79 | 51881 |  |
| sieve | 200 | default (bank1..5) | memory | 231 | 1950 |  |
| sieve | 200 | default (no memory) | keyed | 273 | 2718 |  |
| sieve | 200 | memory | memory | 231 | 1950 |  |
| sieve | 200 | memory, fills as loops | memory | 35 | 2351 | init as loops;  |
| sieve | 200 | keyed | keyed | 273 | 2718 |  |
| sieve | 200 | spanned (cells) | spanned x4 | 250 | 3421 |  |
| sieve | 200 | packed, words keyed | packed | 59 | 4278 |  |
| sieve | 200 | packed, words in bank1 | packed | 50 | 3543 |  |
| sieve | 500 | default (bank1..5) | memory | 531 | 5083 |  |
| sieve | 500 | default (no memory) | packed | 66 | 11352 |  |
| sieve | 500 | memory | memory | 531 | 5083 |  |
| sieve | 500 | memory, fills as loops | memory | 35 | 6084 | init as loops;  |
| sieve | 500 | spanned (cells) | spanned x8 | 554 | 8978 |  |
| sieve | 500 | packed, words keyed | packed | 66 | 11352 |  |
| sieve | 500 | packed, words in bank1 | packed | 56 | 9406 |  |
| sieve | 2000 | default (bank1..5) | spanned x4 | 66 | 42647 | init as loops;  |
| sieve | 2000 | default (no memory) | packed | 99 | 49534 |  |
| sieve | 2000 | spanned (banks) | spanned x4 | 66 | 42647 | init as loops;  |
| sieve | 2000 | packed, words keyed | packed | 99 | 49534 |  |
| sieve | 2000 | packed, words in bank1 | packed | 84 | 41085 |  |
| strings | 200 | default (bank1..5) | memory | 228 | 5678 |  |
| strings | 200 | default (no memory) | keyed | 267 | 7311 |  |
| strings | 200 | memory | memory | 228 | 5678 |  |
| strings | 200 | memory, fills as loops | memory | 32 | 6079 | init as loops;  |
| strings | 200 | keyed | keyed | 267 | 7311 |  |
| strings | 200 | spanned (cells) | spanned x4 | 244 | 8882 |  |
| strings | 500 | default (bank1..5) | memory | 528 | 7278 |  |
| strings | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| strings | 500 | memory | memory | 528 | 7278 |  |
| strings | 500 | memory, fills as loops | memory | 32 | 8279 | init as loops;  |
| strings | 500 | spanned (cells) | spanned x8 | 548 | 11686 |  |
| strings | 2000 | default (bank1..5) | spanned x4 | 60 | 29220 | init as loops;  |
| strings | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| strings | 2000 | spanned (banks) | spanned x4 | 60 | 29220 | init as loops;  |
| enum | 200 | default (bank1..5) | memory | 225 | 5609 |  |
| enum | 200 | default (no memory) | keyed | 267 | 7245 |  |
| enum | 200 | memory | memory | 225 | 5609 |  |
| enum | 200 | memory, fills as loops | memory | 29 | 6010 | init as loops;  |
| enum | 200 | keyed | keyed | 267 | 7245 |  |
| enum | 200 | spanned (cells) | spanned x4 | 244 | 8816 |  |
| enum | 500 | default (bank1..5) | memory | 525 | 7259 |  |
| enum | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| enum | 500 | memory | memory | 525 | 7259 |  |
| enum | 500 | memory, fills as loops | memory | 29 | 8260 | init as loops;  |
| enum | 500 | spanned (cells) | spanned x8 | 548 | 11670 |  |
| enum | 2000 | default (bank1..5) | spanned x4 | 60 | 29220 | init as loops;  |
| enum | 2000 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| enum | 2000 | spanned (banks) | spanned x4 | 60 | 29220 | init as loops;  |
