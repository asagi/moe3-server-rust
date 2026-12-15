# GET /games

## 概要

- 卓の一覧を取得する API
- ステータス指定検索・ユーザー指定検索の 2 種類を提供する
- ステータス指定検索は認証不要、ユーザー指定検索は認証必須
- ユーザー指定検索は、指定ユーザーがプレイヤーとして参加している卓を返す（`status` を併用するとステータスでも絞り込む）
- ステータス指定検索でも `Authorization` を付与すると、各卓の `is_owner` にリクエスト者が卓主かどうかが反映される
- 各卓に卓主のプロフィール（`owner`）を付ける。検索モード・認証の有無・卓のステータスにかかわらず返す
- 終わった卓（感想戦中・クローズ済み）には勝敗（`result`）と最後に遊んだシーズン（`final_season`）を付ける。検索モード・認証の有無にかかわらず返す

## HTTP

- Method: `GET`
- Path: `/games`

## ヘッダ

- Authorization: ユーザー指定検索時のみ必須（`Bearer <access_token>`）
  - ステータス指定検索では任意。付与した場合は `is_owner` の判定に使用する（未登録トークン・形式不正の場合はエラーにせず未ログイン扱い）

## クエリパラメータ

| パラメータ | 型       | 必須 | デフォルト | 説明                           |
| ---------- | -------- | ---- | ---------- | ------------------------------ |
| `status`   | `string` | 任意 | —          | ステータスフィルタ             |
| `user`     | `string` | 任意 | —          | Discord ユーザー ID            |
| `page`     | `number` | 任意 | `1`        | ページ番号（1 以上）           |
| `per_page` | `number` | 任意 | `20`       | 1 ページあたりの件数（1〜100） |

### `status` の受理値

| 値        | 意味                                                                 |
| --------- | -------------------------------------------------------------------- |
| `active`  | 感想戦（Solo・Draw）・クローズ済み・中止済み以外のすべてのステータス |
| `closed`  | 感想戦（Solo・Draw）とクローズ済み                                   |
| `aborted` | 中止済み                                                             |

感想戦の卓は `status=closed` で返り、レスポンスの `status` は `solo` / `draw` になる（クローズ済みの卓は `closed`）。感想戦の卓とクローズ済みの卓は分けずに、下記の並び順で混ぜて返す。

### 検索モード

| `user` | `status` | 動作                                                   |
| ------ | -------- | ------------------------------------------------------ |
| 未指定 | 未指定   | `status=active` として全卓を検索                       |
| 未指定 | 指定     | 指定ステータスの全卓を検索                             |
| 指定   | 未指定   | 指定ユーザーが参加している卓をステータスを問わず検索   |
| 指定   | 指定     | 指定ユーザーが参加している卓のうち指定ステータスを検索 |

### 並び順

検索モード（`status`・`user` の指定）にかかわらず、次の順で返す。並べたあとにページングするので、ページをまたいでも順序は保たれる。

1. 卓番号のない卓（`game_number` が `null`。成立前の卓）を、作成日時の新しい順
2. 卓番号のある卓（成立した卓）を、卓番号の降順

- 卓番号は 7 人そろった時点で振られるため、作成日時の順とは一致しない。成立した卓は作成日時に関係なく卓番号の降順になる
- 同じ条件で並びが決まらない場合は、作成日時の新しい順、卓 UUID の昇順で並べる

## リクエスト例

### アクティブな卓一覧（デフォルト）

```
GET /games
```

### ステータス指定

```
GET /games?status=closed&page=1&per_page=20
```

### ユーザー指定（認証必須）

```
GET /games?user=123456789012345678
Authorization: Bearer <access_token>
```

### ユーザー指定 + ステータス指定（認証必須）

```
GET /games?user=123456789012345678&status=active
Authorization: Bearer <access_token>
```

## 成功レスポンス

- Status: `200 OK`

```json
{
  "games": [
    {
      "game_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "game_number": 42,
      "status": "preparing",
      "season": "1901 年春",
      "next_update_at": "2026-05-10 20:00",
      "regulation": {
        "face_type": "girls",
        "progress_mode": "scheduled",
        "duration_type": "normal"
      },
      "player_count": 3,
      "is_owner": false,
      "is_private": true,
      "owner": {
        "username": "asagi",
        "global_name": "あさぎ"
      },
      "result": null,
      "final_season": null
    },
    {
      "game_uuid": "yyyyyyyy-yyyy-yyyy-yyyy-yyyyyyyyyyyy",
      "game_number": 29,
      "status": "closed",
      "season": null,
      "next_update_at": null,
      "regulation": {
        "face_type": "flags",
        "progress_mode": "scheduled",
        "duration_type": "normal"
      },
      "player_count": 7,
      "is_owner": false,
      "is_private": false,
      "owner": {
        "username": "asagi",
        "global_name": "あさぎ"
      },
      "result": "draw",
      "final_season": "1905 年秋"
    }
  ],
  "total": 2,
  "page": 1,
  "per_page": 20
}
```

### フィールド詳細

#### ゲームオブジェクト

| フィールド       | 型               | 説明                                                 |
| ---------------- | ---------------- | ---------------------------------------------------- |
| `game_uuid`      | `string`         | 卓の UUID                                            |
| `game_number`    | `number \| null` | 卓番号（採番前は `null`）                            |
| `status`         | `string`         | 卓のステータス（下表参照）                           |
| `season`         | `string \| null` | 現在のシーズン（例: `"1901 年春"`）。開始前・感想戦中・クローズ済みは `null` |
| `next_update_at` | `string \| null` | 次回更新日時（JST、`"YYYY-MM-DD HH:mm"` 形式）       |
| `regulation`     | `object`         | レギュレーション情報                                 |
| `player_count`   | `number`         | 現在の参加人数                                       |
| `is_owner`       | `boolean`        | リクエスト者がその卓の卓主か（未認証時は `false`）   |
| `is_private`     | `boolean`        | 鍵卓か（[卓情報取得 API](./games-game-uuid__get.md) の `is_private` と同じ値）。鍵（キーワード）そのものは返さない |
| `owner`          | `object \| null` | 卓主のプロフィール（下表参照）。卓主が見つからない場合は `null` |
| `result`         | `"solo" \| "draw" \| null` | 勝敗（`solo`: 単独勝利、`draw`: 引き分け）。感想戦中（`status` が `solo` / `draw`）とクローズ済み（`closed`）の卓だけ。それ以外は `null` |
| `final_season`   | `string \| null` | 最後に遊んだシーズン（感想戦の直前のフェイズのシーズン。例: `"1905 年秋"`）。`result` と同じく、感想戦中とクローズ済みの卓だけ。それ以外は `null` |

- 感想戦中の卓の `result` は `status` と同じ値になる。クローズ済みの卓は `status` が `closed` になるため、勝敗は `result` で判断する
- `final_season` の書式は `season` と同じ。春のメイン・撤退で終わった卓は `"<年> 年春"`、秋のメイン・撤退・調整で終わった卓は `"<年> 年秋"`

#### `owner` フィールド

| フィールド    | 型               | 説明                                                                                       |
| ------------- | ---------------- | ------------------------------------------------------------------------------------------ |
| `username`    | `string`         | Discord のユーザー名（[卓情報取得 API](./games-game-uuid__get.md) の `players[].user.username` と同じ値） |
| `global_name` | `string \| null` | Discord の表示名（同 `players[].user.global_name` と同じ値）                               |

- Discord の数値 ID（`discord_user_id`）とアバター（`avatar_url`）は返さない

#### `status` の値

| 値            | 意味                     |
| ------------- | ------------------------ |
| `preparing`   | 準備中                   |
| `ready`       | 開始待ち                 |
| `in_progress` | 進行中                   |
| `solo`        | 単独勝利終了（感想戦中） |
| `draw`        | 引き分け終了（感想戦中） |
| `closed`      | クローズ済み             |
| `aborted`     | 中止済み                 |

#### `regulation` フィールド

| フィールド      | 値                            | 意味           |
| --------------- | ----------------------------- | -------------- |
| `face_type`     | `"girls"` / `"flags"`         | 駒の種類       |
| `progress_mode` | `"scheduled"` / `"consensus"` | 進行モード     |
| `duration_type` | `"short"` / `"normal"`        | 対局期間の種類 |

#### ページネーション

| フィールド | 型       | 説明                 |
| ---------- | -------- | -------------------- |
| `total`    | `number` | 条件に合致する総件数 |
| `page`     | `number` | 現在のページ番号     |
| `per_page` | `number` | 1 ページあたりの件数 |

## エラー形式（共通）

```json
{
  "code": "invalid_request | unauthorized | forbidden | repository_error",
  "message": "人間向け説明"
}
```

## 全エラーケース

### `400 Bad Request` — `code: invalid_request`

#### クエリパラメータ

| 条件                              | message                                             |
| --------------------------------- | --------------------------------------------------- |
| `status` に無効な値を指定         | `"status must be 'active', 'closed', or 'aborted'"` |
| `user` が空文字                   | `"user must be a non-empty Discord user id"`        |
| `page` が 1 未満                  | `"page must be 1 or greater"`                       |
| `per_page` が 1 未満または 100 超 | `"per_page must be between 1 and 100"`              |

#### `Authorization` ヘッダ関連（`user` 指定時のみ検証）

| 条件                                                | message                                            |
| --------------------------------------------------- | -------------------------------------------------- |
| Authorization ヘッダ欠落                            | `"authorization header is required"`               |
| Authorization 形式不正（Bearer プレフィックスなし） | `"authorization must start with 'Bearer <token>'"` |
| アクセストークン空（Bearer 後が空文字）             | `"access token is required"`                       |

### `401 Unauthorized` — `code: unauthorized`

| 条件                                                        | message          |
| ----------------------------------------------------------- | ---------------- |
| アクセストークン未登録（DB にユーザーレコードが存在しない） | `"unauthorized"` |

### `403 Forbidden` — `code: forbidden`

| 条件                                            | message               |
| ----------------------------------------------- | --------------------- |
| 他ユーザーの `discord_user_id` を `user` に指定 | `"forbidden: <詳細>"` |

### `503 Service Unavailable` — `code: repository_error`

| 条件             | message                                              |
| ---------------- | ---------------------------------------------------- |
| データベース障害 | `"repository error: repository unavailable: <詳細>"` |

## curl

### アクティブな卓一覧

```sh
curl '{base_path}/games'
```

### ステータス指定（Closed）

```sh
curl '{base_path}/games?status=closed&page=1&per_page=20'
```

### ユーザー指定

```sh
curl '{base_path}/games?user=123456789012345678' \
  -H 'Authorization: Bearer <access_token>'
```

### ユーザー指定 + ステータス指定

```sh
curl '{base_path}/games?user=123456789012345678&status=active' \
  -H 'Authorization: Bearer <access_token>'
```
