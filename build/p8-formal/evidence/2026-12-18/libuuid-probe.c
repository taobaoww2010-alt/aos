#include <stdio.h>
#include <uuid/uuid.h>
int main(void){uuid_t u; char s[37]; uuid_generate(u); uuid_unparse(u,s); printf("%s\n",s); return 0;}
