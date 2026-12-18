# PUT /admin/games/:game_uuid/comment

## 概要

- 卓主または管理者（`is_admin` のアカウント）が卓の募集情報のコメントを書き換える・消す API
- 卓のどの状態でも使える（準備中・開始待ち・進行中・感想戦・クローズ済み・中止済み）
- フェイズの食い違いは確認しない（`season` は受け取らない）
- システムメッセージは出さない
- 今のコメントは `GET /games/:game_uuid` の `game.comment` で取得できる（卓一覧には出さない）

## HTTP

- Method: `PUT`
- Path: `/admin/games/:game_uuid/comment`
- Content-Type: `application/json`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）
- Content-Type: `application/json`

## パスパラメータ

- `game_uuid` (`string`): 対象の卓の UUID（UUID v7 形式）

## リクエストボディ

### 型

- `object`

### パラメータ

- `comment` (`string | null`): 新しいコメント

### 値定義

#### `comment`

- 前後の空白・改行を落として保存する
- `null`・省略・落としたあとが空（空文字・空白だけ）は、コメントを消す（`null` にする）
- 落としたあとの長さが 500 文字（Unicode のコードポイント数。絵文字などのサロゲートペアも 1 文字）を超えたら `400 Bad Request`
- 中の改行（`\n`）はそのまま保存する。HTML のエスケープなどはしない

## リクエスト例

### 書き換え

```json
{
  "comment": "あと 2 人募集中！"
}
```

### 消す

```json
{
  "comment": null
}
```

## 成功レスポンス

- Status: `200 OK`

```json
{
  "game_uuid": "019715e1-b123-7abc-8def-000000000001",
  "comment": "あと 2 人募集中！"
}
```

注意:

- `comment` は保存したあとの値（前後の空白を落としたもの。消した場合は `null`）を返す
- 同じ値で書き換えても `200 OK` を返す（冪等）

## エラー形式（共通）

```json
{
  "code": "invalid_request | unauthorized | not_found | forbidden | repository_error",
  "message": "人間向け説明"
}
```

## 全エラーケース

### `400 Bad Request` — `code: invalid_request`

#### `Authorization` ヘッダ関連

| 条件                                                | `message`                                          |
| --------------------------------------------------- | -------------------------------------------------- |
| Authorization ヘッダ欠落                            | `"authorization header is required"`               |
| Authorization 形式不正（Bearer プレフィックスなし） | `"authorization must start with 'Bearer <token>'"` |
| アクセストークン空（Bearer 後が空文字）             | `"access token is required"`                       |

#### パスパラメータ検証

| 条件                             | `message`                |
| -------------------------------- | ------------------------ |
| `game_uuid` が有効な UUID でない | `"game_uuid is invalid"` |

#### リクエストボディ検証

| 条件                                               | `message`                                  |
| -------------------------------------------------- | ------------------------------------------ |
| 前後の空白を落とした `comment` が 500 文字を超える | `"comment must be at most 500 characters"` |

### `401 Unauthorized` — `code: unauthorized`

| 条件                                                        | `message`        |
| ----------------------------------------------------------- | ---------------- |
| アクセストークン未登録（DB にユーザーレコードが存在しない） | `"unauthorized"` |

### `403 Forbidden` — `code: forbidden`

| 条件                                               | `message`                                                       |
| -------------------------------------------------- | --------------------------------------------------------------- |
| リクエストユーザーが当該卓の卓主でも管理者でもない | `"user is neither the owner of this game nor an administrator"` |

### `404 Not Found` — `code: not_found`

| 条件                           | `message`          |
| ------------------------------ | ------------------ |
| 指定した UUID の卓が存在しない | `"game not found"` |

### `500 Internal Server Error` — `code: repository_error`

| 条件             | `message`                 |
| ---------------- | ------------------------- |
| データベース障害 | `"repository error: ..."` |

## ビジネスルール

- 使える人: 卓主か管理者（`users.is_admin`）。管理者は卓に参加していなくてよい。管理者の成り代わり（`X-Impersonate-User-Name`）は、ほかの卓主権限の API と同じく成り代わり先のユーザーとして判定する
- 使える時: 卓のどの状態でも
- コメントは `games.comment` 列に保存する。卓の進行（`GameRepository::update`）ではコメントを書き換えない
- 排他制御: サーバー全体の `game_update_lock` を取得した上で実行される

## curl

### 書き換え

```
curl -X PUT '{base_path}/admin/games/{game_uuid}/comment' \
  -H 'Authorization: Bearer token-1' \
  -H 'Content-Type: application/json' \
  -d '{"comment":"あと 2 人募集中！"}'
```

### 消す

```
curl -X PUT '{base_path}/admin/games/{game_uuid}/comment' \
  -H 'Authorization: Bearer token-1' \
  -H 'Content-Type: application/json' \
  -d '{"comment":null}'
```
