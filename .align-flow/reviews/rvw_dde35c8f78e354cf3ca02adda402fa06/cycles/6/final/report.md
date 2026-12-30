# 可以批准，带 1 项遗留

P0 × 0，P1 × 0（主线 0 / 异常路径 0），推荐采纳 × 1（P0 0 / P1 1 / P2 0）。对抗评审：意图评审员报出高风险信号：auth, cross_system_contract, irreversible_data。实际模型未溯源。结构判断：沿用现有结构，存储位置的决定本身已存在（ui-setup design 的用户数据目录），缺的只是把它同步进实现方文档的一次性补齐；各成员 design 本就要写清自己的存储位置，换掉任何自己的决定都消除不了这个缺口，也不动根基。

## 逐轮趋势

| 评审次序 | 待决问题 | 主线问题 | 推荐采纳 | 新话题 |
|---|---|---|---|---|
| 1 | 4 | 4 | 11 | 17 |
| 2 | 1 | 1 | 9 | 10 |
| 3 | 3 | 2 | 1 | 4 |
| 4 | 0 | 0 | 3 | 2 |
| 5 | 1 | 0 | 2 | 4 |
| 6 | 0 | 0 | 1 | 1 |

边际效应判断：未到边际效应。依据：R1 是上次修改引出的主线问题。建议：改完后再评一次，只看这几处。

## 推荐采纳

委托修订时，未点名的项按推荐修改。不同意某项时可回复「R<n> 不采纳」。没有待决问题时可以带意见批准，尚未处理的项作为遗留记录，点名不采纳的另记；标「需复评」的除外，改完要再评一次。

- R1 P1｜所属：core-ai、core-engine、qa、ui-setup｜用户数据目录决定缺核心侧落地任务（补写）：openspec/changes/core-ai/design.md、openspec/changes/core-engine/design.md、openspec/changes/core-ai/tasks.md、openspec/changes/core-engine/tasks.md 把 ui-setup design 已定的「用户数据目录」决定同步写进 core-ai design（key 加密文件与非 key 设置 JSON 的存放位置）与 core-engine design（SQLite 历史库的存放位置），并在 core-ai tasks 1.3/1.5、core-engine tasks 3.1 补位置标注，使每个写文件的成员与 Q5 卸载走查按同一落点实现和核对。
  - 影响：文件可能落进安装目录或进程工作目录；卸载走查时数据未按承诺保留，装进 Program Files 时非管理员首次保存 key 即失败；处理：由 align-with-me 在获授权修订时调整本批任务

## 编号回复

/align-with-me 采纳推荐项 [R<n> 不采纳]
