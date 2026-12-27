## composite

| framework | h1 (median results; r1/r2/r3) | h2 (median results; r1/r2/r3) | h3 (median results; r1/r2/r3) | grpc (median results; r1/r2/r3) | ws (median results; r1/r2/r3) | sum |
|---|---:|---:|---:|---:|---:|---:|
| akit | **4225** (#5) <sub>4225/4213/4219</sub> | **1690** (#4) <sub>1706/1699/1667</sub> | **1944** (#3) <sub>1946/1934/1935</sub> | — | — | 7860 |
| akit-tuned | **4472** (#3) <sub>4472/4448/4476</sub> | **1692** (#3) <sub>1656/1695/1696</sub> | **1949** (#1) <sub>1949/1946/1940</sub> | — | — | 8113 |
| akit-evloop | **4336** (#4) <sub>4337/4326/4333</sub> | **1720** (#2) <sub>1719/1724/1720</sub> | **1948** (#2) <sub>1938/1958/1940</sub> | — | — | 8004 |
| fit-main | **3750** (#7) <sub>3743/3749/3750</sub> | **971** (#7) <sub>970/970/967</sub> | **1864** (#6) <sub>1863/1860/1860</sub> | — | — | 6584 |
| fit | **3752** (#6) <sub>3748/3737/3758</sub> | **989** (#6) <sub>946/992/984</sub> | **1922** (#5) <sub>1919/1921/1916</sub> | — | — | 6663 |
| nginx | **3419** (#8) <sub>3421/3398/3415</sub> | **454** (#8) <sub>454/456/452</sub> | **977** (#8) <sub>977/979/970</sub> | — | — | 4851 |
| okena | **4492** (#2) <sub>4488/4498/4496</sub> | **1856** (#1) <sub>1859/1862/1850</sub> | **1928** (#4) <sub>1926/1925/1928</sub> | **0** (#2) <sub>0/0/0</sub> | — | 8276 |
| naati | **4913** (#1) <sub>4917/4898/4913</sub> | **1346** (#5) <sub>1352/1248/1351</sub> | **1770** (#7) <sub>1783/1762/1761</sub> | **0** (#1) <sub>0/0/0</sub> | **0** (#1) <sub>0/0/0</sub> | 8028 |

## points per scored profile (median-of-rounds results through HttpArena's scorer, 0–1000)

| profile | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| baseline | 809 | 961 | 846 | 738 | 730 | 784 | 920 | 1000 |
| baseline-h2 | 716 | 714 | 720 | 354 | 370 | 132 | 1000 | 595 |
| baseline-h3 | 950 | 949 | 951 | 898 | 943 | 714 | 1000 | 837 |
| json-tls | 989 | 995 | 1000 | 832 | 834 | 856 | 994 | 954 |
| limited-conn | 942 | 983 | 985 | 884 | 886 | 956 | 1000 | 987 |
| pipelined | 493 | 536 | 504 | 321 | 328 | 88 | 577 | 1000 |
| static-h2 | 974 | 978 | 1000 | 617 | 619 | 322 | 856 | 751 |
| static-h3 | 994 | 1000 | 997 | 966 | 979 | 263 | 928 | 933 |
| static-tls | 991 | 997 | 1000 | 974 | 975 | 735 | 1000 | 972 |

## per test

Median of 3 rounds (each round's figure is benchmark.sh's best of 3 runs). `±` half the min–max spread of the rounds. CPU = HttpArena's average docker-stats CPU% during the best run (800% = all 8 server CPUs); Mem = its peak. Fixed-rate rows give CPU µs per request (exact, cgroup) and the achieved rate ratio.


### baseline · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 1.04M | 0.5% | 3.83ms | 5.41ms | 836 | 61 MiB |
| akit-tuned | 1.23M | 0.2% | 3.33ms | 4.39ms | 772 | 81 MiB |
| akit-evloop | 1.08M | 0.4% | 3.67ms | 7.27ms | 816 | 59 MiB |
| fit-main | 945k | 0.4% | 4.06ms | 9.21ms | 813 | 68 MiB |
| fit | 934k | 0.1% | 4.12ms | 9.40ms | 811 | 66 MiB |
| nginx | 1.00M | 1.1% | 4.92ms | 8.04ms | 854 | 476 MiB |
| okena | 1.18M | 0.4% | 3.46ms | 4.28ms | 820 | 100 MiB |
| naati | **1.28M** | 0.2% | 3.19ms | 3.85ms | 769 | 242 MiB |

### pipelined · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 6.87M | 0.3% | 6.60ms | 20.5ms | 835 | 62 MiB |
| akit-tuned | 7.46M | 0.4% | 8.80ms | 9.42ms | 811 | 83 MiB |
| akit-evloop | 7.02M | 0.5% | 9.30ms | 9.60ms | 881 | 60 MiB |
| fit-main | 4.47M | 0.6% | 14.3ms | 32.5ms | 822 | 74 MiB |
| fit | 4.57M | 0.5% | 13.9ms | 32.6ms | 868 | 75 MiB |
| nginx | 1.22M | 0.4% | 53.8ms | 80.9ms | 816 | 496 MiB |
| okena | 8.04M | 0.1% | 8.13ms | 8.74ms | 817 | 117 MiB |
| naati | **13.93M** | 0.3% | 4.69ms | 5.31ms | 776 | 237 MiB |

### limited-conn · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 832k | 0.6% | 2.92ms | 35.0ms | 794 | 70 MiB |
| akit-tuned | 869k | 0.2% | 4.25ms | 6.81ms | 731 | 85 MiB |
| akit-evloop | 870k | 0.4% | 4.44ms | 8.42ms | 798 | 69 MiB |
| fit-main | 781k | 0.2% | 5.11ms | 10.0ms | 792 | 74 MiB |
| fit | 783k | 0.3% | 5.11ms | 9.93ms | 790 | 73 MiB |
| nginx | 845k | 0.8% | 4.96ms | 11.9ms | 759 | 479 MiB |
| okena | **884k** | 0.7% | 4.08ms | 6.13ms | 764 | 111 MiB |
| naati | 872k | 0.4% | 4.20ms | 6.50ms | 719 | 287 MiB |

### async · 32000c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | 502k | 0.2% | 51.8ms | 103.7ms | 761 | 749 MiB |
| naati | **654k** | 2.5% | 48.2ms | 57.5ms | 814 | 2150 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### latency-10k · 1024c

| framework | achieved req/s | rate ratio | CPU µs/req | p50 | p99 | mean | Mem peak |
|---|---:|---:|---:|---:|---:|---:|---:|
| okena | 10.0k | 0.998 | 9.32 | 33µs | 50µs | 39µs | 34 MiB |
| naati | 10.0k | 0.998 | 9.93 | 34µs | 50µs | 42µs | 162 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### latency-1m · 1024c

| framework | achieved req/s | rate ratio | CPU µs/req | p50 | p99 | mean | Mem peak |
|---|---:|---:|---:|---:|---:|---:|---:|
| okena | 997k | 0.997 | 7.26 | 79µs | 1.18ms | 123µs | 37 MiB |
| naati | 997k | 0.997 | 7.24 | 84µs | 1.43ms | 143µs | 213 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### json-comp · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | **272k** | 0.4% | 3.05ms | 326.8ms | 822 | 61 MiB |
| naati | 169k | 0.2% | 24.2ms | 38.7ms | 789 | 258 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### json-comp · 16384c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | **270k** | 0.3% | 3.06ms | 1440.0ms | 850 | 140 MiB |
| naati | 166k | 0.3% | 98.0ms | 140.5ms | 790 | 483 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### json-tls · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 439k | 0.3% | – | – | 710 | 109 MiB |
| akit-tuned | 441k | 0.3% | – | – | 618 | 120 MiB |
| akit-evloop | **444k** | 0.3% | – | – | 676 | 105 MiB |
| fit-main | 369k | 1.2% | – | – | 746 | 139 MiB |
| fit | 370k | 0.3% | – | – | 796 | 110 MiB |
| nginx | 380k | 0.5% | – | – | 811 | 682 MiB |
| okena | 441k | 0.5% | – | – | 476 | 146 MiB |
| naati | 423k | 0.3% | – | – | 534 | 649 MiB |

### 8gbit · 512c

| framework | achieved req/s | rate ratio | CPU µs/req | p50 | p99 | mean | Mem peak |
|---|---:|---:|---:|---:|---:|---:|---:|
| okena | 49k | 0.986 | 18.75 | 43µs | 64µs | 76µs | 43 MiB |
| naati | 50k | 0.990 | 19.50 | 43µs | 68µs | 110µs | 243 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### static-tls · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 329k | 0.3% | – | – | 621 | 55 MiB |
| akit-tuned | 331k | 0.3% | – | – | 480 | 81 MiB |
| akit-evloop | **332k** | 0.3% | – | – | 481 | 61 MiB |
| fit-main | 324k | 0.0% | – | – | 605 | 50 MiB |
| fit | 324k | 0.1% | – | – | 592 | 48 MiB |
| nginx | 244k | 0.8% | – | – | 782 | 505 MiB |
| okena | 332k | 0.2% | – | – | 505 | 50 MiB |
| naati | 323k | 0.2% | – | – | 530 | 457 MiB |

### baseline-h2 · 256c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 5.22M | 0.1% | 4.55ms | 7.02ms | 778 | 31 MiB |
| akit-tuned | 5.22M | 0.6% | 4.31ms | 6.43ms | 798 | 42 MiB |
| akit-evloop | 5.29M | 0.2% | 4.19ms | 8.95ms | 805 | 31 MiB |
| fit-main | 2.95M | 0.4% | 7.17ms | 24.5ms | 802 | 143 MiB |
| fit | 3.08M | 0.9% | 6.48ms | 25.8ms | 803 | 140 MiB |
| nginx | 966k | 0.6% | 25.8ms | 52.6ms | 803 | 461 MiB |
| okena | **7.39M** | 0.2% | 1.73ms | 3.37ms | 405 | 88 MiB |
| naati | 4.36M | 0.7% | 5.18ms | 8.47ms | 773 | 193 MiB |

### baseline-h2 · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 5.13M | 0.6% | 18.3ms | 24.9ms | 765 | 57 MiB |
| akit-tuned | 5.11M | 0.5% | 17.5ms | 25.2ms | 764 | 68 MiB |
| akit-evloop | 5.13M | 0.5% | 18.2ms | 36.9ms | 765 | 54 MiB |
| fit-main | 2.17M | 0.6% | 40.5ms | 163.8ms | 763 | 453 MiB |
| fit | 2.26M | 1.1% | 39.4ms | 155.6ms | 766 | 469 MiB |
| nginx | 944k | 0.7% | 104.2ms | 145.9ms | 804 | 508 MiB |
| okena | **7.07M** | 0.1% | 7.04ms | 13.7ms | 404 | 151 MiB |
| naati | 4.24M | 0.0% | 21.0ms | 65.6ms | 767 | 399 MiB |

### static-h2 · 256c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 793k | 3.6% | 9.44ms | 16.5ms | 804 | 76 MiB |
| akit-tuned | 792k | 5.8% | 9.02ms | 19.5ms | 802 | 103 MiB |
| akit-evloop | **827k** | 1.1% | 8.31ms | 17.9ms | 803 | 78 MiB |
| fit-main | 541k | 0.3% | 12.9ms | 38.0ms | 774 | 401 MiB |
| fit | 545k | 0.3% | 12.6ms | 38.0ms | 801 | 346 MiB |
| nginx | 265k | 0.6% | 30.6ms | 57.2ms | 820 | 504 MiB |
| okena | 732k | 0.5% | 10.3ms | 15.6ms | 775 | 248 MiB |
| naati | 715k | 11.1% | 8.09ms | 24.6ms | 748 | 501 MiB |

### static-h2 · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 799k | 1.4% | 37.1ms | 50.6ms | 765 | 381 MiB |
| akit-tuned | 806k | 0.8% | 35.6ms | 48.2ms | 767 | 242 MiB |
| akit-evloop | **807k** | 0.2% | 36.3ms | 74.2ms | 769 | 387 MiB |
| fit-main | 467k | 0.5% | 63.0ms | 146.6ms | 801 | 1229 MiB |
| fit | 467k | 0.3% | 62.4ms | 169.0ms | 803 | 1126 MiB |
| nginx | 261k | 0.3% | 121.6ms | 208.4ms | 785 | 626 MiB |
| okena | 668k | 0.5% | 45.0ms | 62.8ms | 805 | 770 MiB |
| naati | 512k | 1.2% | 48.7ms | 131.9ms | 795 | 1229 MiB |

### baseline-h2c · 256c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 6.52M | 0.5% | 3.55ms | 5.66ms | 805 | 27 MiB |
| akit-tuned | 6.57M | 0.3% | 3.30ms | 4.99ms | 800 | 39 MiB |
| akit-evloop | 6.60M | 0.2% | 3.17ms | 6.89ms | 803 | 26 MiB |
| fit-main | 3.83M | 0.2% | 5.45ms | 19.4ms | 803 | 120 MiB |
| fit | 4.12M | 0.7% | 4.75ms | 19.9ms | 806 | 164 MiB |
| nginx | 664k | 0.3% | 38.3ms | 69.0ms | 803 | 450 MiB |
| okena | **7.83M** | 0.2% | 1.64ms | 1.93ms | 409 | 105 MiB |
| naati | 4.43M | 0.4% | 5.06ms | 8.14ms | 769 | 191 MiB |

### baseline-h2c · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 6.44M | 0.1% | 14.9ms | 17.5ms | 803 | 40 MiB |
| akit-tuned | 6.49M | 0.9% | 13.1ms | 19.0ms | 763 | 56 MiB |
| akit-evloop | 6.52M | 0.3% | 13.1ms | 28.3ms | 802 | 39 MiB |
| fit-main | 3.07M | 0.7% | 29.1ms | 107.0ms | 763 | 316 MiB |
| fit | 3.24M | 0.5% | 28.7ms | 95.3ms | 801 | 313 MiB |
| nginx | 657k | 1.0% | 150.3ms | 276.4ms | 767 | 468 MiB |
| okena | **7.58M** | 0.2% | 6.66ms | 7.98ms | 407 | 196 MiB |
| naati | 4.40M | 1.7% | 20.7ms | 28.8ms | 767 | 227 MiB |

### baseline-h2c · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 6.17M | 0.5% | 31.8ms | 54.8ms | 788 | 76 MiB |
| akit-tuned | 6.24M | 0.1% | 31.7ms | 53.5ms | 776 | 106 MiB |
| akit-evloop | 6.24M | 0.2% | 31.6ms | 54.8ms | 784 | 77 MiB |
| fit-main | 2.87M | 0.9% | 117.9ms | 436.3ms | 804 | 905 MiB |
| fit | 2.89M | 0.3% | 120.0ms | 386.7ms | 754 | 955 MiB |
| nginx | 658k | 0.7% | 601.3ms | 888.6ms | 803 | 542 MiB |
| okena | **6.69M** | 0.6% | 29.5ms | 40.4ms | 381 | 391 MiB |
| naati | 4.31M | 0.1% | 86.7ms | 99.5ms | 750 | 290 MiB |

### json-h2c · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 1.12M | 0.2% | 28.1ms | 38.4ms | 773 | 45 MiB |
| akit-tuned | 1.11M | 0.1% | 28.9ms | 35.1ms | 809 | 64 MiB |
| akit-evloop | 1.12M | 0.3% | 28.5ms | 35.4ms | 807 | 44 MiB |
| fit-main | 828k | 1.0% | 36.0ms | 96.7ms | 766 | 1843 MiB |
| fit | 841k | 1.4% | 36.2ms | 96.9ms | 765 | 2560 MiB |
| nginx | 455k | 0.2% | 71.1ms | 115.4ms | 783 | 464 MiB |
| okena | **2.53M** | 0.3% | 12.3ms | 22.6ms | 806 | 143 MiB |
| naati | 1.34M | 0.4% | 22.7ms | 30.3ms | 803 | 230 MiB |

### json-h2c · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 1.10M | 0.2% | 114.9ms | 141.2ms | 809 | 96 MiB |
| akit-tuned | 1.10M | 0.2% | 116.3ms | 133.6ms | 812 | 119 MiB |
| akit-evloop | 1.10M | 0.5% | 116.1ms | 151.3ms | 812 | 96 MiB |
| fit-main | 748k | 1.4% | 152.0ms | 451.4ms | 803 | 3277 MiB |
| fit | 778k | 0.3% | 151.3ms | 376.9ms | 802 | 5837 MiB |
| nginx | 423k | 0.3% | 304.6ms | 452.1ms | 827 | 525 MiB |
| okena | **2.39M** | 0.3% | 45.4ms | 440.5ms | 804 | 452 MiB |
| naati | 1.31M | 0.2% | 97.3ms | 111.3ms | 762 | 294 MiB |

### baseline-h3 · 64c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 2.06M | 0.2% | 1.65ms | 2.81ms | 324 | 40 MiB |
| akit-tuned | 2.06M | 0.5% | 1.66ms | 2.45ms | 323 | 43 MiB |
| akit-evloop | 2.06M | 0.8% | 1.63ms | 2.47ms | 322 | 40 MiB |
| fit-main | 1.95M | 0.3% | 1.66ms | 2.62ms | 511 | 67 MiB |
| fit | 2.04M | 0.5% | 1.52ms | 3.90ms | 540 | 70 MiB |
| nginx | 1.55M | 0.2% | 2.63ms | 4.09ms | 395 | 522 MiB |
| okena | **2.17M** | 0.4% | 2.05ms | 2.53ms | 134 | 246 MiB |
| naati | 1.81M | 0.3% | 2.28ms | 3.50ms | 320 | 516 MiB |

### static-h3 · 64c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| akit | 401k | 0.2% | 5.80ms | 43.3ms | 583 | 230 MiB |
| akit-tuned | **403k** | 0.1% | 5.78ms | 42.4ms | 584 | 242 MiB |
| akit-evloop | 402k | 0.7% | 5.77ms | 42.2ms | 588 | 222 MiB |
| fit-main | 389k | 0.2% | 5.96ms | 36.6ms | 745 | 139 MiB |
| fit | 395k | 0.0% | 5.87ms | 36.8ms | 738 | 137 MiB |
| nginx | 106k | 0.4% | 29.9ms | 168.3ms | 781 | 642 MiB |
| okena | 374k | 0.4% | 6.13ms | 43.1ms | 404 | 244 MiB |
| naati | 376k | 0.9% | 6.83ms | 47.6ms | 773 | 574 MiB |

### unary-grpc · 256c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | **3.05M** | 0.6% | 4.22ms | 5.15ms | 267 | 114 MiB |
| naati | 2.60M | 0.0% | 4.98ms | 6.37ms | 485 | 195 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### unary-grpc · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | **2.98M** | 0.5% | 17.1ms | 21.3ms | 275 | 134 MiB |
| naati | 2.52M | 0.1% | 20.0ms | 22.8ms | 490 | 233 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### unary-grpc-tls · 256c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | **2.96M** | 0.2% | 4.36ms | 6.82ms | 272 | 87 MiB |
| naati | 2.52M | 0.2% | 5.11ms | 7.09ms | 494 | 229 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### unary-grpc-tls · 1024c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| okena | **2.85M** | 0.1% | 17.5ms | 23.4ms | 288 | 169 MiB |
| naati | 2.41M | 0.1% | 20.5ms | 65.9ms | 486 | 429 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx.

### echo-ws · 512c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **1.51M** | 0.4% | 336µs | 452µs | 768 | 206 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **1.48M** | 0.3% | 2.77ms | 2.94ms | 759 | 240 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws · 16384c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **1.16M** | 0.9% | 14.0ms | 15.4ms | 730 | 354 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws-pipeline · 512c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **23.25M** | 0.3% | 331µs | 444µs | 764 | 206 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws-pipeline · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **22.24M** | 0.4% | 2.92ms | 3.24ms | 799 | 211 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws-pipeline · 16384c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **17.73M** | 0.4% | 14.6ms | 16.8ms | 767 | 354 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws-limited · 512c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **860k** | 0.7% | 318µs | 740µs | 743 | 264 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

### echo-ws-limited · 4096c

| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |
|---|---:|---:|---:|---:|---:|---:|
| naati | **839k** | 0.4% | 3.83ms | 7.43ms | 733 | 244 MiB |

Not subscribed: akit, akit-tuned, akit-evloop, fit-main, fit, nginx, okena.

## akit entries against akit-evloop (event loops + epoll)

| test | akit req/s | akit-tuned req/s | akit-evloop req/s | akit / evloop | tuned / evloop | akit p99 | tuned p99 | evloop p99 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| baseline 4096c | 1.04M | 1.23M | 1.08M | 0.956 | 1.136 | 5.41ms | 4.39ms | 7.27ms |
| pipelined 4096c | 6.87M | 7.46M | 7.02M | 0.978 | 1.063 | 20.5ms | 9.42ms | 9.60ms |
| limited-conn 4096c | 832k | 869k | 870k | 0.957 | 0.998 | 35.0ms | 6.81ms | 8.42ms |
| json-tls 4096c | 439k | 441k | 444k | 0.989 | 0.995 | – | – | – |
| static-tls 1024c | 329k | 331k | 332k | 0.991 | 0.997 | – | – | – |
| baseline-h2 256c | 5.22M | 5.22M | 5.29M | 0.989 | 0.987 | 7.02ms | 6.43ms | 8.95ms |
| baseline-h2 1024c | 5.13M | 5.11M | 5.13M | 1.000 | 0.995 | 24.9ms | 25.2ms | 36.9ms |
| static-h2 256c | 793k | 792k | 827k | 0.959 | 0.957 | 16.5ms | 19.5ms | 17.9ms |
| static-h2 1024c | 799k | 806k | 807k | 0.990 | 0.999 | 50.6ms | 48.2ms | 74.2ms |
| baseline-h2c 256c | 6.52M | 6.57M | 6.60M | 0.989 | 0.995 | 5.66ms | 4.99ms | 6.89ms |
| baseline-h2c 1024c | 6.44M | 6.49M | 6.52M | 0.988 | 0.996 | 17.5ms | 19.0ms | 28.3ms |
| baseline-h2c 4096c | 6.17M | 6.24M | 6.24M | 0.989 | 0.999 | 54.8ms | 53.5ms | 54.8ms |
| json-h2c 1024c | 1.12M | 1.11M | 1.12M | 0.997 | 0.993 | 38.4ms | 35.1ms | 35.4ms |
| json-h2c 4096c | 1.10M | 1.10M | 1.10M | 1.004 | 1.000 | 141.2ms | 133.6ms | 151.3ms |
| baseline-h3 64c | 2.06M | 2.06M | 2.06M | 0.998 | 0.997 | 2.81ms | 2.45ms | 2.47ms |
| static-h3 64c | 401k | 403k | 402k | 0.998 | 1.003 | 43.3ms | 42.4ms | 42.2ms |
