local t = redis.call('TIME')
local now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
local L, R, E = KEYS[1], KEYS[2], KEYS[3]
local op, maxLocks = ARGV[1], tonumber(ARGV[2])
local function drop(tok)
  local v = redis.call('HGET', L, tok)
  if v then
    redis.call('ZREM', R, cjson.decode(v).r .. '\0' .. tok)
    redis.call('HDEL', L, tok)
  end
  redis.call('ZREM', E, tok)
end
-- Each run removes at most 100 expired locks; lookups skip the others.
for _, tok in ipairs(redis.call('ZRANGEBYSCORE', E, '-inf', now, 'LIMIT', 0, 100)) do drop(tok) end
local function live(tok)
  local v = redis.call('HGET', L, tok)
  if not v then return nil end
  local l = cjson.decode(v)
  if l.x ~= 0 and l.x <= now then return nil end
  l.t = tok
  return l
end
local function rooted(lo, hi, out, deepOnly, skipRoot)
  for _, m in ipairs(redis.call('ZRANGEBYLEX', R, lo, hi)) do
    local p = string.find(m, '\0', 1, true)
    if not (skipRoot and string.sub(m, 1, p - 1) == skipRoot) then
      local l = live(string.sub(m, p + 1))
      if l and (not deepOnly or l.z == 0) then table.insert(out, l) end
    end
  end
end
local function at(name, out, deepOnly)
  rooted('[' .. name .. '\0', '(' .. name .. '\1', out, deepOnly, nil)
end
local function covering(name, deep)
  local out = {}
  if name ~= '/' then
    at('/', out, true)
    local acc = ''
    local segs = {}
    for s in string.gmatch(name, '[^/]+') do table.insert(segs, s) end
    for i = 1, #segs - 1 do
      acc = acc .. '/' .. segs[i]
      at(acc, out, true)
    end
  end
  at(name, out, false)
  if deep then
    if name == '/' then
      rooted('[/', '(0', out, false, '/')
    else
      rooted('[' .. name .. '/', '(' .. name .. '0', out, false, nil)
    end
  end
  return out
end
local function expires(l)
  if l.d < 0 then return 0 end
  return now + l.d
end
local function put(tok, l)
  l.t = nil
  redis.call('HSET', L, tok, cjson.encode(l))
  if l.x == 0 then
    redis.call('ZADD', E, '+inf', tok)
  else
    redis.call('ZADD', E, l.x, tok)
  end
end
local status, payload = 'ok', ''
if op == 'create' then
  local tok, l = ARGV[3], cjson.decode(ARGV[4])
  for _, o in ipairs(covering(l.r, l.z == 0)) do
    if o.s == 0 or l.s == 0 then status = 'locked' end
  end
  if status == 'ok' and maxLocks > 0 and redis.call('ZCARD', E) >= maxLocks then status = 'full' end
  if status == 'ok' then
    l.x = expires(l)
    put(tok, l)
    redis.call('ZADD', R, 0, l.r .. '\0' .. tok)
  end
elseif op == 'refresh' then
  local l = live(ARGV[3])
  if l then
    local tok = l.t
    l.d = tonumber(ARGV[4])
    l.x = expires(l)
    put(tok, l)
    l.t = tok
    payload = cjson.encode(l)
  else
    status = 'none'
  end
elseif op == 'unlock' then
  if live(ARGV[3]) then drop(ARGV[3]) else status = 'none' end
elseif op == 'get' then
  local l = live(ARGV[3])
  if l then payload = cjson.encode(l) else status = 'none' end
elseif op == 'lookup' then
  payload = cjson.encode(covering(ARGV[3], ARGV[4] == '1'))
else
  return redis.error_reply('ERR unknown lock operation ' .. op)
end
return {status, payload, redis.call('ZCARD', E)}
