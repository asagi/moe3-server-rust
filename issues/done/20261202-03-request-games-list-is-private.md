# 卓一覧取得 API に、鍵卓かどうかを足す依頼

フロント（moe3-front-rr）の卓一覧で、鍵卓の行に鍵のアイコンを出したい。
卓情報取得 API（`GET /games/:game_uuid`）は `is_private` を返しているが、卓一覧取得 API（`GET /games`）は返していないので、足してほしい。

---

## 1. `GET /games` の各卓に `is_private` を足す【必須】

```json
{
  "game_uuid": "0193...",
  "game_number": 12,
  "status": "preparing",
  "is_private": true,
  ...
}
```

- `is_private`（`boolean`）：鍵卓か。卓情報取得 API の `is_private` と同じ値・同じ名前。
- 鍵（キーワード）そのものは返さないこと。

## 2. ドキュメント

- `docs/api/games__get.md` の卓のフィールドの表に `is_private` を足す。

## 3. テスト

- 鍵卓では `is_private: true`、鍵なしの卓では `false` が返る。
- レスポンスに鍵のキーワードが含まれない。
