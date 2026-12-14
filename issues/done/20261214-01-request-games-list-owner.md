# 卓一覧取得 API で、各卓の卓主の名前を返す依頼

フロント（moe3-front-rr）の卓一覧で、募集中の卓の見出しを「番号未定」から「卓主：<表示名>（@username）」に変えたい。
募集中の卓はまだ卓番号がないので、どの卓か見分けにくい。卓主の名前があれば見分けられる。

今の `GET /games` は `is_owner`（リクエスト者が卓主か）しか返さないので、卓主のプロフィールを足してほしい。

---

## 1. `GET /games` の各卓に `owner` を足す【必須】

```json
{
  "game_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
  "game_number": null,
  "status": "preparing",
  ...
  "is_owner": false,
  "is_private": false,
  "owner": {
    "username": "asagi",
    "global_name": "あさぎ"
  }
}
```

| フィールド           | 型               | 説明                                                                  |
| -------------------- | ---------------- | --------------------------------------------------------------------- |
| `owner`              | `object \| null` | 卓主のプロフィール。卓主が見つからない場合は `null`                   |
| `owner.username`     | `string`         | Discord のユーザー名（[卓情報取得 API](../docs/api/games-game-uuid__get.md) の `players[].user.username` と同じ値） |
| `owner.global_name`  | `string \| null` | Discord の表示名（同 `players[].user.global_name` と同じ値）          |

- 返すのは `username` と `global_name` だけにする。`discord_user_id`（数値 ID）と `avatar_url` は返さない。
  - 数値 ID は画面に出さない方針なので、一覧でも返さない。
  - アバターは一覧では使わない。
- 卓のステータスにかかわらず、すべての卓に付ける（フロントが使うのは募集中の卓だけだが、出し分けはフロントでする）。
- ステータス指定検索・ユーザー指定検索のどちらでも付ける。認証の有無にかかわらず返す（卓情報取得 API の `players` も未認証で見られるので、公開してよい情報）。

### 実装のヒント

- `GameSummary` にはもう `owner_user_uuid` がある（一覧の SQL で `game_players` の `is_owner != 0` から取っている）ので、それを使って `users` から引けば足りるはず。
- 1 ページ最大 100 件なので、卓ごとに `user_repository.find_by_uuid` を呼んでも問題ない量。まとめて引けるならそのほうがよい。

## 2. ドキュメント

- `docs/api/games__get.md` の成功レスポンスの例と「ゲームオブジェクト」の表に `owner` を足す。

## 3. テスト

- 一覧の各卓に、卓主の `username` と `global_name` が入る。
- `global_name` がない卓主は `global_name: null` になる。
- ユーザー指定検索（`user` 指定）でも `owner` が入る。
- 卓主が参加者でない（または `users` にいない）卓は `owner: null` になり、エラーにならない。
- `discord_user_id` と `avatar_url` が含まれない。

---

## フロント側の対応（参考）

- `GameSummary` 型に `owner` を足す。
- 卓一覧で、募集中（`preparing`）の卓だけ見出しを「卓主：<表示名>（@username）」にする。表示名は `global_name`、なければ `username`。
- `owner` が `null` のときは今までどおり「番号未定」と出す。
- 進行中などの卓は今までどおり「第 N 卓」と出す。
