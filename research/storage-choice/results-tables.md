| benchmark | N | configuration | layout | lines | executed | note |
|---|---:|---|---|---:|---:|---|
| sequential | 200 | default (bank1..5) | memory | 227 | 4033 |  |
| sequential | 200 | default (no memory) | keyed | 264 | 5666 |  |
| sequential | 200 | keyed | keyed | 264 | 5666 |  |
| sequential | 200 | table, full | table | 470 | 9666 |  |
| sequential | 200 | table, hybrid | table, 200 keyed | 264 | 5666 |  |
| sequential | 200 | tables, chosen by cost | keyed | 264 | 5666 |  |
| sequential | 500 | default (bank1..5) | memory | 527 | 10033 |  |
| sequential | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sequential | 500 | table, full | table | 629 | 28617 | init as loops;  |
| sequential | 500 | table, hybrid | table, 262 keyed | 866 | 21924 |  |
| sequential | 500 | tables, chosen by cost | table, 262 keyed | 866 | 21924 |  |
| sequential | 750 | default (bank1..5) | spanned x2 | 795 | 18103 |  |
| sequential | 750 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sequential | 750 | table, full | table | 920 | 42908 | init as loops;  |
| sequential | 750 | table, hybrid | table, 262 keyed | 670 | 41418 | init as loops;  |
| sequential | 750 | tables, chosen by cost | table, 262 keyed | 670 | 41418 | init as loops;  |
| random | 200 | default (bank1..5) | memory | 230 | 18313 |  |
| random | 200 | default (no memory) | keyed | 267 | 22946 |  |
| random | 200 | keyed | keyed | 267 | 22946 |  |
| random | 200 | table, full | table | 473 | 34446 |  |
| random | 200 | table, hybrid | table, 200 keyed | 267 | 22946 |  |
| random | 200 | tables, chosen by cost | keyed | 267 | 22946 |  |
| random | 500 | default (bank1..5) | memory | 530 | 18613 |  |
| random | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| random | 500 | table, full | table | 632 | 39297 | init as loops;  |
| random | 500 | table, hybrid | table, 262 keyed | 869 | 32288 |  |
| random | 500 | tables, chosen by cost | table, 262 keyed | 869 | 32288 |  |
| random | 750 | default (bank1..5) | spanned x2 | 788 | 25765 |  |
| random | 750 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| random | 750 | table, full | table | 923 | 41838 | init as loops;  |
| random | 750 | table, hybrid | table, 262 keyed | 673 | 40592 | init as loops;  |
| random | 750 | tables, chosen by cost | table, 262 keyed | 673 | 40592 | init as loops;  |
| sparse-init | 200 | default (bank1..5) | memory | 222 | 1769 |  |
| sparse-init | 200 | default (no memory) | keyed | 262 | 2425 |  |
| sparse-init | 200 | keyed | keyed | 262 | 2425 |  |
| sparse-init | 200 | table, full | table | 468 | 3975 |  |
| sparse-init | 200 | table, hybrid | table, 200 keyed | 262 | 2425 |  |
| sparse-init | 200 | tables, chosen by cost | keyed | 262 | 2425 |  |
| sparse-init | 500 | default (bank1..5) | memory | 522 | 2069 |  |
| sparse-init | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sparse-init | 500 | table, full | table | 627 | 8826 | init as loops;  |
| sparse-init | 500 | table, hybrid | table, 262 keyed | 864 | 3955 |  |
| sparse-init | 500 | tables, chosen by cost | table, 262 keyed | 864 | 3955 |  |
| sparse-init | 750 | default (bank1..5) | spanned x2 | 783 | 3254 |  |
| sparse-init | 750 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| sparse-init | 750 | table, full | table | 918 | 11367 | init as loops;  |
| sparse-init | 750 | table, hybrid | table, 262 keyed | 668 | 10899 | init as loops;  |
| sparse-init | 750 | tables, chosen by cost | table, 262 keyed | 668 | 10899 | init as loops;  |
| read-heavy | 200 | default (bank1..5) | memory | 21 | 26009 |  |
| read-heavy | 200 | default (no memory) | keyed | 61 | 36445 |  |
| read-heavy | 200 | keyed | keyed | 61 | 36445 |  |
| read-heavy | 200 | table, full | table | 267 | 62445 |  |
| read-heavy | 200 | table, hybrid | table, 200 keyed | 61 | 36445 |  |
| read-heavy | 200 | tables, chosen by cost | keyed | 61 | 36445 |  |
| read-heavy | 500 | default (bank1..5) | memory | 21 | 27509 |  |
| read-heavy | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| read-heavy | 500 | table, full | table | 617 | 66095 |  |
| read-heavy | 500 | table, hybrid | table, 262 keyed | 363 | 60067 |  |
| read-heavy | 500 | tables, chosen by cost | table, 262 keyed | 363 | 60067 |  |
| read-heavy | 750 | default (bank1..5) | spanned x2 | 35 | 44531 |  |
| read-heavy | 750 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| read-heavy | 750 | table, full | table | 908 | 69136 |  |
| read-heavy | 750 | table, hybrid | table, 262 keyed | 654 | 66818 |  |
| read-heavy | 750 | tables, chosen by cost | table, 262 keyed | 654 | 66818 |  |
| const-index | 200 | default (bank1..5) | scalar | 24 | 11013 |  |
| const-index | 200 | default (no memory) | scalar | 24 | 11013 |  |
| const-index | 200 | keyed | keyed | 60 | 11049 |  |
| const-index | 200 | table, full | table | 60 | 11049 |  |
| const-index | 200 | table, hybrid | table, 200 keyed | 60 | 11049 |  |
| const-index | 200 | tables, chosen by cost | scalar | 24 | 11013 |  |
| const-index | 500 | default (bank1..5) | scalar | 24 | 11013 |  |
| const-index | 500 | default (no memory) | scalar | 24 | 11013 |  |
| const-index | 500 | table, full | table | 110 | 11099 |  |
| const-index | 500 | table, hybrid | table, 262 keyed | 110 | 11099 |  |
| const-index | 500 | tables, chosen by cost | scalar | 24 | 11013 |  |
| const-index | 750 | default (bank1..5) | scalar | 24 | 11013 |  |
| const-index | 750 | default (no memory) | scalar | 24 | 11013 |  |
| const-index | 750 | table, full | table | 151 | 11140 |  |
| const-index | 750 | table, hybrid | table, 262 keyed | 151 | 11140 |  |
| const-index | 750 | tables, chosen by cost | scalar | 24 | 11013 |  |
| bool-flags | 200 | default (bank1..5) | memory | 226 | 17036 |  |
| bool-flags | 200 | default (no memory) | keyed | 266 | 21026 |  |
| bool-flags | 200 | keyed | keyed | 266 | 21026 |  |
| bool-flags | 200 | packed, words keyed | packed | 56 | 38806 |  |
| bool-flags | 200 | table, full | table | 472 | 30911 |  |
| bool-flags | 200 | table, hybrid | table, 200 keyed | 266 | 21026 |  |
| bool-flags | 200 | tables, chosen by cost | keyed | 266 | 21026 |  |
| bool-flags | 500 | default (bank1..5) | memory | 526 | 18556 |  |
| bool-flags | 500 | default (no memory) | packed | 63 | 40993 |  |
| bool-flags | 500 | packed, words keyed | packed | 63 | 40993 |  |
| bool-flags | 500 | table, full | table | 631 | 39082 | init as loops;  |
| bool-flags | 500 | table, hybrid | table, 262 keyed | 868 | 31814 |  |
| bool-flags | 500 | tables, chosen by cost | table, 262 keyed | 868 | 31814 |  |
| bool-flags | 750 | default (bank1..5) | spanned x2 | 792 | 25981 |  |
| bool-flags | 750 | default (no memory) | packed | 69 | 42871 |  |
| bool-flags | 750 | packed, words keyed | packed | 69 | 42871 |  |
| bool-flags | 750 | table, full | table | 922 | 44445 | init as loops;  |
| bool-flags | 750 | table, hybrid | table, 262 keyed | 672 | 42910 | init as loops;  |
| bool-flags | 750 | tables, chosen by cost | table, 262 keyed | 672 | 42910 | init as loops;  |
| sieve | 200 | default (bank1..5) | memory | 231 | 1950 |  |
| sieve | 200 | default (no memory) | keyed | 273 | 2718 |  |
| sieve | 200 | keyed | keyed | 273 | 2718 |  |
| sieve | 200 | packed, words keyed | packed | 62 | 3553 |  |
| sieve | 200 | table, full | table | 482 | 4548 |  |
| sieve | 200 | table, hybrid | table, 200 keyed | 273 | 2718 |  |
| sieve | 200 | tables, chosen by cost | keyed | 273 | 2718 |  |
| sieve | 500 | default (bank1..5) | memory | 531 | 5083 |  |
| sieve | 500 | default (no memory) | packed | 69 | 9482 |  |
| sieve | 500 | packed, words keyed | packed | 69 | 9482 |  |
| sieve | 500 | table, full | table | 641 | 16467 | init as loops;  |
| sieve | 500 | table, hybrid | table, 262 keyed | 882 | 10973 |  |
| sieve | 500 | tables, chosen by cost | table, 262 keyed | 882 | 10973 |  |
| sieve | 750 | default (bank1..5) | spanned x2 | 800 | 10783 |  |
| sieve | 750 | default (no memory) | packed | 75 | 14640 |  |
| sieve | 750 | packed, words keyed | packed | 75 | 14640 |  |
| sieve | 750 | table, full | table | 932 | 25113 | init as loops;  |
| sieve | 750 | table, hybrid | table, 262 keyed | 686 | 24333 | init as loops;  |
| sieve | 750 | tables, chosen by cost | packed | 75 | 14640 |  |
| strings | 200 | default (bank1..5) | memory | 228 | 5678 |  |
| strings | 200 | default (no memory) | keyed | 267 | 7311 |  |
| strings | 200 | keyed | keyed | 267 | 7311 |  |
| strings | 200 | table, full | table | 476 | 11311 |  |
| strings | 200 | table, hybrid | table, 200 keyed | 267 | 7311 |  |
| strings | 200 | tables, chosen by cost | keyed | 267 | 7311 |  |
| strings | 500 | default (bank1..5) | memory | 528 | 7278 |  |
| strings | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| strings | 500 | table, full | table | 635 | 19562 | init as loops;  |
| strings | 500 | table, hybrid | table, 262 keyed | 876 | 13845 |  |
| strings | 500 | tables, chosen by cost | table, 262 keyed | 876 | 13845 |  |
| strings | 750 | default (bank1..5) | spanned x2 | 794 | 11131 |  |
| strings | 750 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| strings | 750 | table, full | table | 926 | 24887 | init as loops;  |
| strings | 750 | table, hybrid | table, 262 keyed | 680 | 24039 | init as loops;  |
| strings | 750 | tables, chosen by cost | table, 262 keyed | 680 | 24039 | init as loops;  |
| enum | 200 | default (bank1..5) | memory | 225 | 5609 |  |
| enum | 200 | default (no memory) | keyed | 267 | 7245 |  |
| enum | 200 | keyed | keyed | 267 | 7245 |  |
| enum | 200 | table, full | table | 476 | 11245 |  |
| enum | 200 | table, hybrid | table, 200 keyed | 267 | 7245 |  |
| enum | 200 | tables, chosen by cost | keyed | 267 | 7245 |  |
| enum | 500 | default (bank1..5) | memory | 525 | 7259 |  |
| enum | 500 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| enum | 500 | table, full | table | 635 | 19546 | init as loops;  |
| enum | 500 | table, hybrid | table, 262 keyed | 876 | 13829 |  |
| enum | 500 | tables, chosen by cost | table, 262 keyed | 876 | 13829 |  |
| enum | 750 | default (bank1..5) | spanned x2 | 794 | 11131 |  |
| enum | 750 | default (no memory) | — | — | — | no storage fits array 'a' (scalar: it is indexed at run time; memory:  |
| enum | 750 | table, full | table | 926 | 24887 | init as loops;  |
| enum | 750 | table, hybrid | table, 262 keyed | 680 | 24039 | init as loops;  |
| enum | 750 | tables, chosen by cost | table, 262 keyed | 680 | 24039 | init as loops;  |
