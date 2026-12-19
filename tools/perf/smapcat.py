import sys,collections,re
pid=sys.argv[1]
c=collections.Counter(); name=None
for line in open(f'/proc/{pid}/smaps'):
    if re.match(r'^[0-9a-f]+-[0-9a-f]+ ',line):
        parts=line.split()
        name=parts[5] if len(parts)>5 else '[anon]'
        name=name.split('/')[-1]
    elif line.startswith('Rss:'):
        c[name]+=int(line.split()[1])
for k,v in c.most_common(12): print("%7.1f %s"%(v/1024,k))
