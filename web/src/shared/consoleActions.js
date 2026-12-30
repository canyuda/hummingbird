/* 四套主题外壳共用的真实后端动作封装（零假数据、零模拟故障/模拟上报） */
import { CHANNEL_TYPE_LABELS } from './constants'

export const channelTypeLabel = (t) => CHANNEL_TYPE_LABELS[t] || t

export const channelSummary = (c) => {
  const ok = Number(c?.ok_7d ?? 0)
  const fail = Number(c?.failed_7d ?? 0)
  return { ok, fail, total: ok + fail, lastOk: c?.last_ok_at || '暂无成功记录' }
}

export const taskSummary = (t) => {
  const total = Number(t?.total_7d ?? 0)
  const ok = Number(t?.ok_7d ?? 0)
  return { total, ok }
}

export const useConsoleActions = (props, emit) => {
  const refreshAll = () => emit('refresh')
  const refreshQueue = () => emit('refresh-queue')
  const refreshLogs = () => emit('refresh-logs')

  const testChannel = async (c) => {
    props.notify(`正在测试渠道「${c.name}」…`)
    try {
      const r = await props.api('POST', `/api/channels/${c.id}/test`)
      props.notify(
        r.ok
          ? `渠道「${c.name}」连通（${r.cost_ms}ms${r.via_proxy ? '，经代理' : ''}）`
          : `渠道测试失败：${r.error}`,
      )
    } catch (e) {
      props.notify('渠道测试失败：' + e.message)
    }
  }

  const toggleChannel = async (c) => {
    try {
      await props.api('PUT', `/api/channels/${c.id}`, { enabled: !c.enabled })
      props.notify(c.enabled ? `已停用渠道「${c.name}」` : `已启用渠道「${c.name}」`)
      refreshAll()
    } catch (e) {
      props.notify('操作失败：' + e.message)
    }
  }

  const deleteChannel = (c, onDone) =>
    props.askConfirm(
      '删除渠道',
      `确定删除渠道「${c.name}」？若仍被任务或失联告警的主/备渠道引用，服务端将返回 409 并提示先解绑。`,
      async () => {
        try {
          await props.api('DELETE', `/api/channels/${c.id}`)
          props.notify('渠道已删除')
          refreshAll()
          onDone?.()
        } catch (e) {
          props.notify('删除失败：' + e.message)
        }
      },
    )

  const deleteTemplate = (t, onDone) =>
    props.askConfirm(
      '删除模板',
      `确定删除模板「${t.name}」？若仍被任务或心跳引用，服务端将返回 409 并阻止删除。`,
      async () => {
        try {
          await props.api('DELETE', `/api/templates/${t.id}`)
          props.notify('模板已删除')
          refreshAll()
          onDone?.()
        } catch (e) {
          props.notify('删除失败：' + e.message)
        }
      },
    )

  const toggleTask = async (t) => {
    try {
      await props.api('PUT', `/api/tasks/${t.id}`, { enabled: !t.enabled })
      props.notify(t.enabled ? `已停用任务「${t.name}」` : `已启用任务「${t.name}」`)
      refreshAll()
    } catch (e) {
      props.notify('操作失败：' + e.message)
    }
  }

  const regenTaskToken = (t) =>
    props.askConfirm(
      '重置任务令牌',
      `「${t.name}」的旧令牌将立即失效，确定重新生成？`,
      async () => {
        try {
          const r = await props.api('POST', `/api/tasks/${t.id}/token/regenerate`)
          refreshAll()
          emit('token-issued', {
            title: `新任务令牌 · ${t.name}`,
            token: r.token,
            curl: `curl -X POST http://<host>:8080/api/push \\\n  -H "Authorization: Bearer ${r.token}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"variables":{"host":"pi"}}'`,
          })
        } catch (e) {
          props.notify('重置失败：' + e.message)
        }
      },
    )

  const deleteTask = (t, onDone) =>
    props.askConfirm(
      '删除任务',
      `确定删除任务「${t.name}」？其绑定配置将被一并删除，不影响独立失联告警。`,
      async () => {
        try {
          await props.api('DELETE', `/api/tasks/${t.id}`)
          props.notify('任务已删除')
          refreshAll()
          onDone?.()
        } catch (e) {
          props.notify('删除失败：' + e.message)
        }
      },
    )

  const toggleHeartbeat = async (h) => {
    try {
      await props.api('PUT', `/api/heartbeats/${h.id}`, { enabled: !h.enabled })
      refreshAll()
    } catch (e) {
      props.notify('操作失败：' + e.message)
    }
  }

  const testHeartbeat = async (h) => {
    props.notify(`正在发送「${h.name}」模拟失联测试通知…`)
    try {
      const r = await props.api('POST', `/api/heartbeats/${h.id}/test`, { kind: 'down' })
      const list = r.results || []
      const okItems = list.filter((it) => it.status === 'ok')
      if (okItems.length) {
        const desc = okItems
          .map((it) => `${it.fallback ? '[备]' : '[主]'}${it.channel}(${it.cost_ms ?? 0}ms)`)
          .join('、')
        props.notify(`心跳「${h.name}」测试送达：${desc}（不改状态/不写日志）`)
      } else {
        const errTxt = list.map((it) => `${it.channel}:${it.error || it.status}`).join('；')
        props.notify(`心跳测试失败：${errTxt || '无可用渠道'}`)
      }
    } catch (e) {
      props.notify('心跳测试失败：' + e.message)
    }
  }

  const regenHeartbeatToken = (h) =>
    props.askConfirm(
      '重置心跳令牌',
      `「${h.name}」的旧上报 URL 将立即失效，确定重置？`,
      async () => {
        try {
          const r = await props.api('POST', `/api/heartbeats/${h.id}/token/regenerate`)
          refreshAll()
          emit('token-issued', {
            title: `新心跳上报令牌 · ${h.name}`,
            token: r.token,
            curl: `curl -fsS http://<host>:8080/hb/${r.token}`,
          })
        } catch (e) {
          props.notify('重置失败：' + e.message)
        }
      },
    )

  const deleteHeartbeat = (h, onDone) =>
    props.askConfirm(
      '删除失联告警',
      `确定删除失联告警「${h.name}」？`,
      async () => {
        try {
          await props.api('DELETE', `/api/heartbeats/${h.id}`)
          props.notify('失联告警已删除')
          refreshAll()
          onDone?.()
        } catch (e) {
          props.notify('删除失败：' + e.message)
        }
      },
    )

  const drainQueue = async () => {
    try {
      const r = await props.api('POST', '/api/queue/drain')
      props.notify(`队列触发完成，本次处理 ${r.processed ?? 0} 条`)
      refreshAll()
    } catch (e) {
      props.notify('触发失败：' + e.message)
    }
  }

  const cancelQueueItem = (q, onDone) =>
    props.askConfirm(
      '取消队列条目',
      `确定取消队列条目 #${q.id}（${q.title || '无标题'}）？`,
      async () => {
        try {
          await props.api('DELETE', `/api/queue/${q.id}`)
          props.notify('已取消该队列条目')
          refreshQueue()
          onDone?.()
        } catch (e) {
          props.notify('取消失败：' + e.message)
        }
      },
    )

  const fetchLogDetail = async (row) => {
    try {
      const r = await props.api('GET', `/api/messages/${row.id}`)
      return r.message
    } catch (e) {
      props.notify('加载详情失败：' + e.message)
      return null
    }
  }

  /* 快捷维护开关：开启 defer/drop 时统一传 maintenance_until: ""（持续生效直至手动关闭） */
  const setQuickMaintenance = async (mode) => {
    try {
      await props.api('PUT', '/api/settings', {
        maintenance_mode: mode,
        maintenance_until: '',
      })
      props.notify(
        mode === 'off'
          ? '维护模式已关闭，延后队列已唤醒'
          : `已进入全局维护模式（${mode === 'drop' ? '丢弃' : '延后'}，直至手动关闭）`,
      )
      refreshAll()
    } catch (e) {
      props.notify('切换维护模式失败：' + e.message)
    }
  }

  const copyDemoCurl = async () => {
    const curl = `curl -X POST http://<host>:8080/api/push \\\n  -H "Authorization: Bearer <任务token>" \\\n  -H "Content-Type: application/json" \\\n  -d '{"template":"巡检","variables":{"host":"pi","status":"ok"}}'`
    try {
      await navigator.clipboard.writeText(curl)
      props.notify('已复制 curl /api/push 示例')
    } catch {
      props.notify('复制失败，请手动复制')
    }
  }

  const renderTemplateSample = async (tpl, sampleVars = {}) => {
    try {
      return await props.api('POST', `/api/templates/${tpl.id}/render`, { variables: sampleVars })
    } catch (e) {
      return { error: e.message }
    }
  }

  const applyLogFilter = () => {
    props.logFilter.page = 1
    refreshLogs()
  }

  const gotoLogPage = (p, totalPages) => {
    if (p < 1 || p > totalPages || p === props.logFilter.page) return
    props.logFilter.page = p
    refreshLogs()
  }

  return {
    testChannel,
    toggleChannel,
    deleteChannel,
    deleteTemplate,
    toggleTask,
    regenTaskToken,
    deleteTask,
    toggleHeartbeat,
    testHeartbeat,
    regenHeartbeatToken,
    deleteHeartbeat,
    drainQueue,
    cancelQueueItem,
    fetchLogDetail,
    setQuickMaintenance,
    copyDemoCurl,
    renderTemplateSample,
    applyLogFilter,
    gotoLogPage,
  }
}
