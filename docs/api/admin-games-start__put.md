# PUT /admin/games/:game_uuid/start

## 概要

- 卓主または管理者（`is_admin` のアカウント）が、開戦前夜（募集中・開始待ち）の間に、卓の開始日と更新時刻（時）をまとめて変更する API
- 保存するときは、次の 3 つをまとめて変える
  - レギュレーションの `start_date`（開始日）
  - レギュレーションの `first_period_hour`（開始時刻。毎日の更新時刻もこの時の 00 分に戻る）
  - 次回更新時刻 `next_update_at`（＝開始日時。`start_date` の `first_period_hour` 時 00 分、JST）
- 開始日時が変わった場合、システムメッセージ（`start_changed`）をメッセージ DB に追記する
- `dry_run: true` を指定すると、検証だけをして保存せずに、変更の結果（1901 年春のメインフェイズの期限）を返す。確定前の確認に使う
- 開戦前夜は [`PUT /admin/games/:game_uuid/next-update-at`](./admin-games-next-update-at__put.md) では変えられない。開始日時だけを変えると毎日の更新時刻とずれ、最初のメインフェイズが極端に短くなるため

## HTTP

- Method: `PUT`
- Path: `/admin/games/:game_uuid/start`
- Content-Type: `application/json`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）
- Content-Type: `application/json`

## パスパラメータ

- `game_uuid` (`string`): 対象の卓の UUID（UUID v7 形式）

## リクエストボディ

### 型

- `object`

### 必須パラメータ

- `start_date` (`string`): 開始日（JST、`YYYY-MM-DD`）
- `first_period_hour` (`integer`): 更新時刻（JST、`0`〜`23` の時）。分は指定しない（常に 00 分）

### 任意パラメータ

- `dry_run` (`boolean`): `true` なら検証と試算だけをして保存しない（システムメッセージも追記しない）。省略時は `false`

## リクエスト例

```json
{
  "start_date": "2026-12-06",
  "first_period_hour": 21,
  "dry_run": true
}
```

## 成功レスポンス

- Status: `200 OK`

```json
{
  "game_uuid": "019715e1-b123-7abc-8def-000000000001",
  "start_at": "2026-12-06 21:00",
  "next_update_at": "2026-12-06 21:00",
  "following_update_at": "2026-12-07 21:00"
}
```

| フィールド            | 型               | 説明                                                                                 |
| --------------------- | ---------------- | ------------------------------------------------------------------------------------ |
| `game_uuid`           | `string`         | 卓の UUID                                                                            |
| `start_at`            | `string`         | 変更後の開始日時（JST、`"YYYY-MM-DD HH:mm"`。卓情報取得 API の `start_at` と同じ形） |
| `next_update_at`      | `string`         | 変更後の次回更新時刻（開戦前夜なので `start_at` と同じ）                             |
| `following_update_at` | `string \| null` | 1901 年春のメインフェイズの期限（JST）                                               |

`following_update_at` について:

- 変更後のレギュレーションで、[更新期限の計算](../regulation.md#更新期限の計算)と同じ規則で計算する（[`PUT /admin/games/:game_uuid/next-update-at`](./admin-games-next-update-at__put.md) の `following_update_at` と同じ）
- 例（開始日 `2026-12-06`、更新時刻 `21` の場合）
  - 通常・定時進行: `2026-12-07 21:00`（開始日の翌日の新しい更新時刻）
  - 通常・合意進行: `2026-12-07 21:00`（24 時間後）
  - 短期: `2026-12-06 21:30`（30 分後）
- `dry_run` でない（保存する）ときも返す

注意:

- 開始日時が変わった場合のみ、システムメッセージ「開始日時が {start_at} に変更されました（毎日の更新時刻は {first_period_hour} 時）。」を追記する（種類は `start_changed`。`params` は [ログ取得 API](./games-game-uuid-logs-season__get.md) を参照）。`dry_run` のときと、今と同じ開始日・更新時刻を指定したときは追記しない

## エラー形式（共通）

```json
{
  "code": "invalid_request | next_update_too_soon | unauthorized | not_found | forbidden | repository_error",
  "message": "人間向け説明"
}
```

## エラー一覧

| HTTP ステータス | code                   | 説明                                                                                                                   |
| --------------- | ---------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| 400             | `invalid_request`      | リクエスト形式不正（ヘッダ欠落、`start_date` の形式不正、`first_period_hour` が範囲外など）                            |
| 400             | `next_update_too_soon` | 開始日時が現在時刻 + 30 分以前（次回更新時刻変更 API と同じコード）                                                    |
| 401             | `unauthorized`         | アクセストークンが無効または未指定                                                                                     |
| 403             | `forbidden`            | 卓主でも管理者でもないユーザー、または開戦前夜（募集中・開始待ち）以外での実行（開始後・募集不成立で中止された卓など） |
| 404             | `not_found`            | 指定 `game_uuid` の卓が存在しない                                                                                      |
| 500             | `repository_error`     | DB 操作エラー                                                                                                          |

`dry_run` のときも、エラーは保存するときと同じに返す。

## ビジネスルール

- 卓主または管理者（`users.is_admin`）のみ実行可能。管理者は卓に参加していなくてよい。`X-Impersonate-User-Name` 付きのリクエストは成り代わり先のアカウントとして判定する
- 実行可能: 卓のステータスが `preparing`（募集中）または `ready`（開始待ち）で、最新フェイズが `Ready`（開戦前夜）のとき
- `start_date` は `YYYY-MM-DD`（JST）形式
- `first_period_hour` は `0`〜`23`
- 開始日時（`start_date` の `first_period_hour` 時 00 分、JST）が「現在時刻 + 30 分」以前ならエラー（`next_update_too_soon`）。卓を作るときと同じ決まり。延長も前倒しもできる
- 今と同じ開始日・更新時刻（かつ次回更新時刻がその開始日時と同じ）なら、何もせずに成功する（30 分以内でもエラーにしない）
- 排他制御: `game_update_lock` を取得した上で実行

## curl

```bash
curl -X PUT https://example.com/admin/games/019715e1-b123-7abc-8def-000000000001/start \
  -H "Authorization: Bearer <access_token>" \
  -H "Content-Type: application/json" \
  -d '{"start_date":"2026-12-06","first_period_hour":21,"dry_run":true}'
```
