# 卓に、卓主が書く募集情報のコメントを持たせる依頼

フロント（moe3-front-rr）で、募集情報にコメント欄を足したい。

- 卓を作るときに、卓主がコメント（改行あり、500 文字まで）を書ける。
- 作ったあとも、卓主が卓情報のページ（`/games/{uuid}`）でいつでも書き直せる・消せる。
- 卓情報のページで、だれでも読める。卓一覧には出さない。

---

## 1. `POST /games` で `comment` を受け取る【必須】

```json
{
  "face_type": 1,
  "duration_type": 2,
  "start_date": "2026-12-20",
  "first_period_hour": 21,
  "requested_power": null,
  "keyword": null,
  "comment": "初心者歓迎です。\nのんびり進めたいので、チャットは気軽にどうぞ。"
}
```

| フィールド | 型               | 説明                                                         |
| ---------- | ---------------- | ------------------------------------------------------------ |
| `comment`  | `string \| null` | 任意。省略・`null`・空文字（前後の空白を落として空）は未記入 |

- 前後の空白・改行を落として保存する（フロントも落として送る）。落としたあと空なら `null` で保存する。
- 落としたあとの長さが 500 文字（Unicode のコードポイント数。Rust の `chars().count()`）を超えたら `400 invalid_request`（message 例: `"comment must be at most 500 characters"`）。
- 改行（`\n`）はそのまま保存する。HTML のエスケープなどはしない（フロントでテキストとして出す）。

## 2. `GET /games/{uuid}` で `comment` を返す【必須】

```json
{
  "game": {
    "game_uuid": "...",
    ...
    "draw_proposal": false,
    "comment": "初心者歓迎です。\nのんびり進めたいので、チャットは気軽にどうぞ。"
  }
}
```

- 未記入は `null`。認証の有無・卓の状態にかかわらず返す（鍵卓でも返す）。
- `GET /games`（卓一覧）には足さなくてよい。

## 3. `PUT /admin/games/{uuid}/comment` を作る【必須】

卓主がコメントを書き換える・消す。

```http
PUT /admin/games/{game_uuid}/comment
Authorization: Bearer <token>
Content-Type: application/json

{ "comment": "あと 2 人募集中！" }
```

成功レスポンス（200）:

```json
{ "game_uuid": "...", "comment": "あと 2 人募集中！" }
```

- `comment` は `string | null`。`null`・空文字（前後の空白を落として空）は消す（`null` にする）。
- 前後の空白の落とし方と 500 文字の上限は `POST /games` と同じ。超えたら `400 invalid_request`。
- 使える人：卓主だけ（ほかは `403 forbidden`、message `"user is not the owner of this game"`）。管理者の成り代わり（`X-Impersonate-User-Name`）は、ほかの卓主の操作と同じ扱いでよい。
- 使える時：卓のどの状態でも（募集中・開始待ち・進行中・感想戦・クローズ済み・中止）。フェイズの食い違いは見ないので、`season` は受け取らない。
- システムメッセージは出さない。
- エラーは、ほかの `/admin/games/{uuid}/...` と同じ形（`invalid_request` / `unauthorized` / `not_found` / `forbidden` / `repository_error`）。

## 4. ドキュメント

- `docs/api/games__post.md` のリクエストボディに `comment` を足す。
- `docs/api/games-game-uuid__get.md` の成功レスポンスの例と表に `comment` を足す。
- `docs/api/admin-games-comment__put.md` を新しく書く。

## 5. テスト

- `POST /games` で `comment` を省略・`null`・空白だけにすると、`GET /games/{uuid}` は `comment: null`。
- `POST /games` で前後に空白・改行のあるコメントを送ると、落としたものが返る。中の改行は残る。
- 500 文字ちょうど（絵文字などのサロゲートペアも 1 文字）は通り、501 文字は `400 invalid_request`。
- `PUT /admin/games/{uuid}/comment` で書き換え・`null` で消せる。卓主以外は `403 forbidden`。
- クローズ済み・中止の卓でも卓主は書き換えられる。

---

## フロント側の対応（参考。先に実装済み）

- `GameDetail` 型に `comment`（サーバー対応までは省略可）を、`CreateGameBody` に `comment` を足した。
- 新規卓作成フォームに「コメント」の入力欄（500 文字まで、文字数を表示）を足し、確認画面にも出す。
- 卓情報のページの卓主カードの下にコメントを出す。卓主には「編集」（未記入なら「書く」）を出し、その場で書き換えて `PUT /admin/games/{uuid}/comment` を呼ぶ。卓主以外には、未記入なら何も出さない。
