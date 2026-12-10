set w 0
INIT:
lookup unit c w
sensor c c @name
write 0 @this c
op add w w 1
jump INIT lessThan w 48
set p 3
OUTER:
op mul pp p p
jump SUM greaterThan pp 4999
op sub j p 1
op shr j j 1
op idiv wi j 53
op mod b j 53
lookup unit c wi
sensor c c @name
read x @this c
op shr x x b
op and x x 1
jump NEXT notEqual x 0
op mul t p 2
set m pp
INNER:
jump NEXT greaterThan m 4999
op sub j m 1
op shr j j 1
op idiv wi j 53
op mod b j 53
lookup unit c wi
sensor c c @name
read x @this c
op shl k 1 b
op or x x k
write x @this c
op add m m t
jump INNER always
NEXT:
op add p p 2
jump OUTER always
SUM:
set sum 2
set count 1
set i 1
S:
jump PRINT greaterThanEq i 2500
op idiv wi i 53
op mod b i 53
lookup unit c wi
sensor c c @name
read x @this c
op shr x x b
op and x x 1
jump SK notEqual x 0
op mul t i 2
op add t t 1
op add sum sum t
op add count count 1
SK:
op add i i 1
jump S always
PRINT:
print "Primes up to "
print 4999
print ": "
print count
print "\nSum: "
print sum
printflush message1
stop
