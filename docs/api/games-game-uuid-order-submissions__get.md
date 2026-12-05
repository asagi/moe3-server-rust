# GET /games/:game_uuid/order-submissions

## 概要

- 卓の命令の確定（[`PUT /games/:game_uuid/orders`](./games-game-uuid-orders__put.md)）の履歴を返す API
- 「いつ・誰が・どの命令で確定したか（失敗したか）」を、管理者が後から確かめるために使う（フロントの管理者モードの「確定ログ」ページ）
- **トークンの本人が管理者**（`users.is_admin`）のときだけ返す。卓主・参加者でも管理者でなければ `403`
- `X-Impersonate-User-Name` が付いていても、切り替え先ではなく**トークンの本人**で判定する（フロントは視点変更中でもこのヘッダを付けずに呼ぶ想定）
- 卓の状態にかかわらず返す（感想戦・クローズ・中止の後も返す）
- 並び順は新しい順（`id` の降順）。ページングはしない

## HTTP

- Method: `GET`
- Path: `/games/:game_uuid/order-submissions`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）

## パスパラメータ

- `game_uuid` (`string`): 対象卓の UUID（UUID v7 形式）

## クエリパラメータ

| パラメータ | 型       | 必須 | 説明                                                                                   |
| ---------- | -------- | ---- | -------------------------------------------------------------------------------------- |
| `season`   | `string` | 任意 | そのシーズンの履歴だけ返す（例：`1902s`。大文字・小文字は区別しない）。省略・空なら全シーズン |

- `season` はリクエストボディの `season`（フロントが見ていたフェイズ）で絞り込む。存在しないシーズンを指定しても `200` で空配列を返す。

## 成功レスポンス

- Status: `200 OK`

```json
{
  "submissions": [
    {
      "id": 124,
      "created_at": "2026-12-05 21:05:10",
      "user": { "username": "asagix", "global_name": "Asagi", "avatar_url": "https://..." },
      "actor": { "username": "admin", "global_name": "管理人", "avatar_url": null },
      "power": "e",
      "season": "1902s",
      "phase_kind": "main",
      "status": 409,
      "error_code": "phase_conflict",
      "orders": []
    },
    {
      "id": 123,
      "created_at": "2026-12-05 21:03:41",
      "user": { "username": "asagix", "global_name": "Asagi", "avatar_url": "https://..." },
      "actor": null,
      "power": "e",
      "season": "1902s",
      "phase_kind": "main",
      "status": 200,
      "error_code": null,
      "orders": [
        { "unit_power": "e", "unit_kind": "a", "location": "nwy", "order_kind": "move", "dest": "bel", "via_convoy": true },
        { "unit_power": "e", "unit_kind": "f", "location": "nth", "order_kind": "convoy", "target_location": "nwy", "target_dest": "bel" }
      ]
    }
  ]
}
```

| フィールド              | 型                | 説明                                                                                                                         |
| ----------------------- | ----------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `id`                    | `number`          | 履歴の連番                                                                                                                   |
| `created_at`            | `string`          | 受けた時刻（JST、`"YYYY-MM-DD HH:mm:ss"`。秒まで）                                                                           |
| `user`                  | `object`          | 命令を確定したユーザー（視点変更中は切り替え先のユーザー）。`username` / `global_name` / `avatar_url`。Discord のユーザー ID は返さない |
| `actor`                 | `object \| null`  | 視点変更で実際に操作した管理者（形は `user` と同じ）。視点変更していなければ `null`                                          |
| `power`                 | `string \| null`  | 担当国の記号。卓が無い・参加者でない・担当国がないときは `null`                                                              |
| `season` / `phase_kind` | `string`          | リクエストボディの値（フロントが見ていたフェイズ）。送られたままの値                                                          |
| `status`                | `number`          | 返した HTTP ステータス（`200` / `400` / `403` / `404` / `409` / `500`）                                                      |
| `error_code`            | `string \| null`  | 失敗したときのエラーコード（`invalid_order` / `forbidden` / `not_found` / `phase_conflict` / `repository_error`）。成功なら `null` |
| `orders`                | `Order[] \| null` | 送られた命令（[命令の確定 API](./games-game-uuid-orders__put.md) の `Order` と同じ形。値の無いフィールドは省略）。読めなかったときは `null` |

- `user` / `actor` のユーザーが見つからないときは、`username` を空文字、`global_name` / `avatar_url` を `null` にする。
- 認証に失敗したリクエスト（`401`）など、履歴に残らないリクエストがある（[命令の確定 API の「確定の履歴」](./games-game-uuid-orders__put.md#確定の履歴)）。

## エラー形式（共通）

```json
{
  "code": "invalid_request | unauthorized | forbidden | not_found | repository_error",
  "message": "人間向け説明"
}
```

## 全エラーケース

| Status | `code`             | 条件                                                           | `message`（例）                                       |
| ------ | ------------------ | -------------------------------------------------------------- | ----------------------------------------------------- |
| `400`  | `invalid_request`  | `game_uuid` が有効な UUID でない                               | `"game_uuid is invalid"`                              |
| `401`  | `unauthorized`     | Authorization ヘッダが無い・形式不正・アクセストークン未登録   | `"unauthorized"`                                      |
| `403`  | `forbidden`        | トークンの本人が管理者でない                                   | `"only administrators can view order submissions"`    |
| `404`  | `not_found`        | 卓が存在しない                                                 | `"game not found"`                                    |
| `500`  | `repository_error` | データベース障害                                               | `"repository error: ..."`                             |

- `403` の判定は `404` の判定より先に行う（管理者でなければ、卓があるかどうかも返さない）。

## curl

```bash
curl '{base_path}/games/{game_uuid}/order-submissions?season=1902s' \
  -H 'Authorization: Bearer token-admin'
```
