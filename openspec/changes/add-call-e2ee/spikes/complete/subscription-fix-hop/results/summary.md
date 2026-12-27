
## held-brave-after: 3 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, video, audio, catalog.json | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 0 of 3; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 3 of 3
page errors: 0 []; bridge refusals: {}

## held-brave-before: 3 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 5163 | 5163 | 5163 | 5163 | 1299 | 1933 | 1931 | 0 | n/a | no/yes/no | held until a group of each of 4 subscriptions arrived |
| 2 | 4706 | 4706 | 4706 | 4706 | 1299 | 1702 | 1705 | 0 | n/a | no/no/no | held until a group of each of 4 subscriptions arrived |
| 3 | 5086 | 5086 | 5086 | 5086 | 1299 | 1891 | 1896 | 0 | n/a | no/no/no | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 3 of 3; total FETCH sent by the reader: 14955; relay received 14955, opened 14955; publisher received 14955
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 8}

## held-firefox-after: 3 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 0 of 3; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 3 of 3
page errors: 0 []; bridge refusals: {}

## held-firefox-before: 3 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 4438 | 4438 | 4438 | 4438 | 1299 | 1566 | 1573 | 0 | n/a | no/no/no | held until a group of each of 4 subscriptions arrived |
| 2 | 4502 | 4502 | 4502 | 4502 | 1299 | 1599 | 1604 | 0 | n/a | no/no/no | held until a group of each of 4 subscriptions arrived |
| 3 | 4206 | 4206 | 4206 | 4206 | 1299 | 1452 | 1455 | 0 | n/a | no/no/no | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 3 of 3; total FETCH sent by the reader: 13146; relay received 13146, opened 13146; publisher received 13146
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 9}

## natural-brave-after: 10 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json | no/yes/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, audio | no/no/yes | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json, video | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | video, audio | no/yes/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json, video | yes/yes/no | not held |
| 7 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks | no/no/no | not held |
| 8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, audio | no/no/yes | not held |
| 9 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | video | no/yes/no | not held |
| 10 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
joins with at least one FETCH: 0 of 10; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 8 of 10
page errors: 0 []; bridge refusals: {}

## natural-brave-before: 10 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 1299 | 1299 | 1299 | 1299 | 1299 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 3 | 2825 | 2825 | 2825 | 2825 | 300 | 2525 | 0 | 0 | n/a | yes/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 5 | 3366 | 3366 | 3366 | 3366 | 1299 | 2067 | 0 | 0 | n/a | no/yes/no | not held |
| 6 | 1299 | 1299 | 1299 | 1299 | 1299 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 7 | 5031 | 5031 | 5031 | 5031 | 1299 | 1865 | 1867 | 0 | n/a | no/no/no | not held |
| 8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 9 | 3294 | 3294 | 3294 | 3294 | 1299 | 1995 | 0 | 0 | n/a | no/no/no | not held |
| 10 | 2551 | 2551 | 2551 | 2551 | 300 | 2251 | 0 | 0 | n/a | yes/no/no | not held |
joins with at least one FETCH: 7 of 10; total FETCH sent by the reader: 19665; relay received 19665, opened 19665; publisher received 19665
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 27}

## natural-firefox-after: 10 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 7 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 9 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 10 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
joins with at least one FETCH: 0 of 10; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 0 of 10
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 26}

## natural-firefox-before: 10 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 7 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 9 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
| 10 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held |
joins with at least one FETCH: 0 of 10; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 30}

## quiet-brave-after: 2 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json, video | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
joins with at least one FETCH: 0 of 2; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 1 of 2
page errors: 0 []; bridge refusals: {}

## quiet-brave-before: 2 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 13311 | 13311 | 13310 | 13310 | 1299 | 12012 | 0 | 0 | n/a | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
joins with at least one FETCH: 1 of 2; total FETCH sent by the reader: 13311; relay received 13311, opened 13310; publisher received 13310
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 6}

## quiet-firefox-after: 2 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
joins with at least one FETCH: 0 of 2; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 0 of 2
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 5}

## quiet-firefox-before: 2 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
joins with at least one FETCH: 0 of 2; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 6}

## quiet2-brave-before: 1 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 13006 | 13006 | 13006 | 13006 | 1299 | 0 | 11707 | 0 | n/a | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
joins with at least one FETCH: 1 of 1; total FETCH sent by the reader: 13006; relay received 13006, opened 13006; publisher received 13006
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 3}

## quiet2-firefox-before: 1 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | n/a | no/no/no | not held after resume: {"catalog.json": 0, "video": 0, "audio": 0, "bridge.tracks": 0} |
joins with at least one FETCH: 0 of 1; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 3}

## repair-held-brave: 3 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, audio, video | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 0 of 3; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 3 of 3
page errors: 0 []; bridge refusals: {}

## repair-held-firefox: 3 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 0 of 3; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 3 of 3
page errors: 0 []; bridge refusals: {}

## repair-natural-brave: 5 joins, 0 errored, browser ['158.0.8127.108']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, audio | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json | no/no/no | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json | no/no/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | video | no/no/no | not held |
joins with at least one FETCH: 0 of 5; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 4 of 5
page errors: 0 []; bridge refusals: {}

## repair-natural-firefox: 5 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
joins with at least one FETCH: 0 of 5; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 0 of 5
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 13}

## review2-held-brave: 3 joins, 0 errored, browser ['159.0.8154.113']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, audio, video | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 0 of 3; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 3 of 3
page errors: 0 []; bridge refusals: {}

## review2-held-firefox: 3 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | bridge.tracks, catalog.json, video, audio | yes/yes/yes | held until a group of each of 4 subscriptions arrived |
joins with at least one FETCH: 0 of 3; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 3 of 3
page errors: 0 []; bridge refusals: {}

## review2-natural-brave: 5 joins, 0 errored, browser ['159.0.8154.113']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | audio | no/no/no | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | catalog.json, video | no/no/no | not held |
joins with at least one FETCH: 0 of 5; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 4 of 5
page errors: 0 []; bridge refusals: {}

## review2-natural-firefox: 5 joins, 0 errored, browser ['161.0.1']
| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 3 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
| 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |  | no/no/no | not held |
joins with at least one FETCH: 0 of 5; total FETCH sent by the reader: 0; relay received 0, opened 0; publisher received 0
joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): 0 of 5
page errors: 0 []; bridge refusals: {'frame_refused:too_old': 14}
