# PUT /admin/games/:game_uuid/next-update-at

## 概要

- 卓主が自分の卓の次回更新時刻 `next_update_at` を変更する（延長・前倒し）API
- 本 API はメインフェイズ・感想戦の間だけ実行できる
- 開戦前夜（募集中・開始待ち）は本 API では変えられない（`403 forbidden`）。開始日と更新時刻をまとめて変える [`PUT /admin/games/:game_uuid/start`](./admin-games-start__put.md) を使う
- 感想戦の `next_update_at` は卓を閉じる時刻なので、変えるとその時刻に卓が閉じる
- リクエストが成功して時刻が変わった場合、システムメッセージをメッセージ DB に追記する
- `dry_run: true` を指定すると、検証だけをして保存せずに、変更の結果（その次のメインフェイズの期限）を返す。確定前の確認ダイアログに使う

## HTTP

- Method: `PUT`
- Path: `/admin/games/:game_uuid/next-update-at`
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

- `season` (`string`): 現在シーズン（例: `"1901s"`, `"1903f"`, `"debrief"`）
- `next_update_at` (`string`): 変更後の次回更新時刻（`YYYY-MM-DD HH:MM`、JST）

### 任意パラメータ

- `dry_run` (`boolean`): `true` なら検証と試算だけをして保存しない（システムメッセージも追記しない）。省略時は `false`

## リクエスト例

```json
{
  "season": "1901s",
  "next_update_at": "2099-06-15 14:00"
}
```

試算だけをする場合:

```json
{
  "season": "1901s",
  "next_update_at": "2099-06-15 14:00",
  "dry_run": true
}
```

## 成功レスポンス

- Status: `200 OK`

```json
{
  "game_uuid": "019715e1-b123-7abc-8def-000000000001",
  "next_update_at": "2099-06-15 14:00",
  "following_update_at": "2099-06-16 00:00"
}
```

| フィールド            | 型               | 説明                                                                                        |
| --------------------- | ---------------- | ------------------------------------------------------------------------------------------- |
| `game_uuid`           | `string`         | 卓の UUID                                                                                   |
| `next_update_at`      | `string`         | 変更後の次回更新時刻（リクエストで指定した JST 文字列をそのまま返す）                       |
| `following_update_at` | `string \| null` | 変更後の `next_update_at` で今のフェイズが進んだときの、その次のメインフェイズの期限（JST） |

`following_update_at` について:

- [更新期限の計算](../regulation.md#更新期限の計算)と同じ規則で計算する
- 撤退・調整フェイズは起きないものとして計算する
- 感想戦なら、そのあとのフェイズはない（卓が閉じる）ので `null`
- 合意進行の卓は、合意が成立せず期限切れで進んだものとして計算する
- 例（変更後の `next_update_at` が `2099-06-15 14:00` の場合）
  - 通常・定時進行（`first_period_hour = 0`）: `2099-06-16 00:00`（変更後の期限の日付の翌日の開始時刻）
  - 通常・合意進行: `2099-06-16 14:00`（24 時間後）
  - 短期: `2099-06-15 14:30`（30 分後）
- `dry_run` でない（保存する）ときも返す

注意:

- 時刻が変わった場合のみ、システムメッセージ「次回更新時刻が {next_update_at} に変更されました。」を追記する（感想戦でも同じ）。`dry_run` のときと、今と同じ時刻を指定したときは追記しない

## エラー形式（共通）

```json
{
  "code": "invalid_request | next_update_too_soon | unauthorized | not_found | forbidden | phase_conflict | repository_error",
  "message": "人間向け説明"
}
```

## エラー一覧

| HTTP ステータス | code                   | 説明                                                                                |
| --------------- | ---------------------- | ----------------------------------------------------------------------------------- |
| 400             | `invalid_request`      | リクエスト形式不正（ヘッダ欠落、season 形式不正、日時形式不正、5 分刻みでないなど） |
| 400             | `next_update_too_soon` | 変更後の `next_update_at` が現在時刻 + 30 分以前                                    |
| 401             | `unauthorized`         | アクセストークンが無効または未指定                                                  |
| 403             | `forbidden`            | 卓主以外、またはメインフェイズ・感想戦以外（開戦前夜・撤退・調整）での実行          |
| 404             | `not_found`            | 指定 `game_uuid` の卓が存在しない                                                   |
| 409             | `phase_conflict`       | リクエストの `season` とサーバー側の現在シーズンが不一致                            |
| 500             | `repository_error`     | DB 操作エラー                                                                       |

`dry_run` のときも、エラーは保存するときと同じに返す。

## ビジネスルール

- 卓主のみ実行可能
- 実行可能フェイズ: `SpringMain` / `FallMain` / `Debrief`
  - 開戦前夜（`Ready`）は、開始日時だけを変えると毎日の更新時刻（`first_period_hour`）とずれるため、本 API では変えられない（[`PUT /admin/games/:game_uuid/start`](./admin-games-start__put.md) を使う）
- `season` は `"debrief"` または `"YYYYs"` / `"YYYYf"`（英字の大小文字は許容）
- `next_update_at` は `YYYY-MM-DD HH:MM`（JST）形式
- `next_update_at` の分（MM）は 5 分刻み
- 延長も前倒しもできる（卓の種類によらず同じ）
- 変更後の `next_update_at` が「現在時刻 + 30 分」以前ならエラー（`next_update_too_soon`）。延長でも前倒しでも同じ
  - 短期の卓のメインフェイズは期限が常に 30 分以内なので、事実上前倒しはできない
- 今の `next_update_at` と同じ時刻なら、何もせずに成功する（30 分以内でもエラーにしない）
- 排他制御: `game_update_lock` を取得した上で実行

## curl

```bash
curl -X PUT https://example.com/admin/games/019715e1-b123-7abc-8def-000000000001/next-update-at \
  -H "Authorization: Bearer <access_token>" \
  -H "Content-Type: application/json" \
  -d '{"season":"1901s","next_update_at":"2099-06-15 14:00","dry_run":true}'
```
