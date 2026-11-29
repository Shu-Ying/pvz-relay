# Windows 局域网接力协议

当前服务端通过 IPv4 TCP 承载一局，开服时可选两个或三个固定座位，默认联调端口为 `27015`。客户端参数 `-relay=IPv4:port:seat` 开启接力，`-relay-test=IPv4:port:seat` 额外启用模拟突破按键。协议版本 3 增加服务器座位表和定向赠送。服务端和所有客户端需一起更新。

消息为 ASCII 文本，每行以 LF 结尾。客户端请求最多 256 字节。该连接用于可信局域网，消息和重连凭据以明文传输。服务端根据连接确定来源座位。

| 客户端命令 | 服务端响应 |
| --- | --- |
| `JOIN 3 seat key` | `JOINED` 或 `ERR JOIN`。首次加入座位。 |
| `RESUME 3 seat key` | `JOINED` 或 `ERR JOIN`。原座位与键须存在于同一场对局。 |
| `SYNC` | 零条或多条投递，最后一行 `STATE ready paused result board_revision roster`。结果为 `R`、`V` 或 `D`。名单按座位顺序编码，如三人房 `101` 表示座位 2 离线。 |
| `BREACH id kind row body helmet chill` | `BREACHED id` 或 `REJECT id`。重复 ID 和相同载荷返回原受理结果。 |
| `ACKZ source id` | `OK`。草坪生成僵尸后确认。 |
| `GIFT id to` | `GIFTED id` 或 `REJECT id`。客户端确认后扣 100，服务端只向指定座位投递 80 点阳光。 |
| `ACKS source id` | `OK`。这笔赠送的阳光生成后确认。 |
| `PAUSE value` | `OK`。值为 0 或 1，更新当前座位的手动暂停。 |
| `CLEAR board_revision` | `OK` 或 `RETRY`。草坪清场并处理完本地待确认事件后发送。 |

僵尸投递格式为 `ZOMBIE source id kind row body helmet chill`，阳光为 `SUN source id amount`。接收端生成一枚对应点数的阳光，在草坪生成后按来源座位及 ID 去重。新突破会使相关草坪的旧清场报告失效。
